use crate::events::permitted;
use crate::gate::{self, Activity, Admitted, Caller, Cx, Grants};
use crate::host::{AppHost, Code, OpError};
use craft_ext_core::id::ExtensionId;
use craft_ext_core::permission::Permission;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

pub const BUDGET: Duration = Duration::from_millis(50);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Point {
    BeforeCommand,
    AfterCommand,
    BeforeSave,
    BeforeExport,
}

impl Point {
    pub const ALL: [Point; 4] = [Point::BeforeCommand, Point::AfterCommand, Point::BeforeSave, Point::BeforeExport];

    pub fn name(self) -> &'static str {
        match self {
            Point::BeforeCommand => "before-command",
            Point::AfterCommand => "after-command",
            Point::BeforeSave => "before-save",
            Point::BeforeExport => "before-export",
        }
    }

    pub fn parse(name: &str) -> Result<Point, OpError> {
        Point::ALL.into_iter().find(|point| point.name() == name).ok_or_else(|| OpError::invalid(format!("there is no hook named {name}")))
    }
}

#[derive(Debug)]
pub enum Verdict {
    Run { id: String, args: Value },
    Rewritten(Admitted),
    Cancelled { by: ExtensionId },
}

#[derive(Debug)]
pub struct Before {
    pub verdict: Verdict,
    pub failures: Vec<(ExtensionId, OpError)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    New,
    Merge,
}

pub type Ask<'a> = dyn FnMut(&Caller, &Value) -> Receiver<Result<Value, OpError>> + 'a;
pub type Tell<'a> = dyn FnMut(&Caller, &Value) + 'a;

struct Hooked {
    caller: Caller,
    points: BTreeSet<Point>,
}

#[derive(Default)]
pub struct Hooks {
    hooked: BTreeMap<ExtensionId, Hooked>,
    stepped: BTreeSet<ExtensionId>,
}

impl Hooks {
    pub fn subscribe(&mut self, caller: &Caller, grants: &dyn Grants, points: &[&str]) -> Result<(), OpError> {
        permitted(caller, grants, &Permission::AppHooks)?;
        let points = points.iter().map(|name| Point::parse(name)).collect::<Result<BTreeSet<_>, _>>()?;
        self.hooked.insert(caller.plugin.clone(), Hooked { caller: caller.clone(), points });
        Ok(())
    }

    pub fn unsubscribe(&mut self, plugin: &ExtensionId) {
        self.hooked.remove(plugin);
        self.stepped.remove(plugin);
    }

    pub fn before_command<H: AppHost>(
        &mut self,
        host: &H,
        grants: &dyn Grants,
        activity: &mut Activity,
        id: &str,
        args: Value,
        ask: &mut Ask<'_>,
    ) -> Before {
        self.stepped.clear();
        let (mut id, mut args) = (id.to_owned(), args);
        let mut rewritten: Option<Admitted> = None;
        let mut failures = Vec::new();
        let deadline = Instant::now() + BUDGET;
        for caller in self.callers(grants, Point::BeforeCommand) {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                failures.push((
                    caller.plugin.clone(),
                    OpError::new(Code::Budget, "the hooks before this command used its 50 ms; this hook was not asked"),
                ));
                continue;
            }
            let payload = json!({ "hook": Point::BeforeCommand.name(), "command": id, "args": args });
            let answer = match ask(&caller, &payload).recv_timeout(left) {
                Ok(Ok(answer)) => answer,
                Ok(Err(error)) => {
                    failures.push((caller.plugin.clone(), error));
                    continue;
                }
                Err(RecvTimeoutError::Timeout) => {
                    failures.push((
                        caller.plugin.clone(),
                        OpError::new(Code::Budget, "the hooks did not answer within the command's 50 ms; it ran with the rewrites made so far"),
                    ));
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => {
                    failures.push((caller.plugin.clone(), OpError::new(Code::Cancelled, "the hook stopped before answering")));
                    continue;
                }
            };
            if answer.get("cancel") == Some(&Value::Bool(true)) {
                return Before { verdict: Verdict::Cancelled { by: caller.plugin }, failures };
            }
            let (next_id, next_args) = match (answer.get("id"), answer.get("args")) {
                (None, None) => continue,
                (Some(Value::String(next)), next_args) => (next.clone(), next_args.cloned().unwrap_or_else(|| json!({}))),
                (None, Some(next_args)) => (id.clone(), next_args.clone()),
                (Some(_), _) => {
                    failures.push((caller.plugin.clone(), OpError::invalid("a hook rewrite needs {\"id\": \"command.id\", \"args\": {...}}")));
                    continue;
                }
            };
            let call = json!({ "id": next_id, "args": next_args }).to_string();
            match gate::admit(host, &mut Cx { caller: &caller, grants, activity }, "app.run", call.as_bytes()) {
                Ok(admitted) => {
                    (id, args) = (next_id, next_args);
                    rewritten = Some(admitted);
                }
                Err(error) => failures.push((caller.plugin.clone(), error)),
            }
        }
        let verdict = match rewritten {
            Some(admitted) => Verdict::Rewritten(admitted),
            None => Verdict::Run { id, args },
        };
        Before { verdict, failures }
    }

    pub fn notify(&mut self, grants: &dyn Grants, point: Point, payload: &Value, tell: &mut Tell<'_>) -> Result<usize, OpError> {
        if point == Point::BeforeCommand {
            return Err(OpError::invalid("before-command hooks are asked through before_command"));
        }
        let callers = self.callers(grants, point);
        let payload = json!({ "hook": point.name(), "payload": payload });
        for caller in &callers {
            tell(caller, &payload);
        }
        Ok(callers.len())
    }

    pub fn edit_step(&mut self, plugin: &ExtensionId) -> Step {
        if self.stepped.insert(plugin.clone()) { Step::New } else { Step::Merge }
    }

    fn callers(&mut self, grants: &dyn Grants, point: Point) -> Vec<Caller> {
        self.hooked.retain(|_, hooked| permitted(&hooked.caller, grants, &Permission::AppHooks).is_ok());
        self.hooked.values().filter(|hooked| hooked.points.contains(&point)).map(|hooked| hooked.caller.clone()).collect()
    }
}
