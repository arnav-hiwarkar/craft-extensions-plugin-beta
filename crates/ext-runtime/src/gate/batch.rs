use super::{Call, Caller, Grants, authorize, run_one};
use crate::host::{AppHost, OpError};
use serde_json::{Map, Value};

const SHAPE: &str = "app.batch: expected {\"steps\": [{\"op\": \"app.run\", \"args\": {...}}, ...]}";

pub(super) fn steps(args: Value) -> Result<Vec<(String, Value)>, OpError> {
    let Value::Object(mut fields) = args else { return Err(OpError::invalid(SHAPE)) };
    let Some(Value::Array(steps)) = fields.remove("steps") else { return Err(OpError::invalid(SHAPE)) };
    if steps.is_empty() {
        return Err(OpError::invalid("app.batch: there are no steps"));
    }
    steps
        .into_iter()
        .enumerate()
        .map(|(index, step)| {
            let Value::Object(mut step) = step else { return Err(OpError::invalid(SHAPE)) };
            let Some(Value::String(op)) = step.remove("op") else { return Err(OpError::invalid(SHAPE)) };
            let args = step.remove("args").unwrap_or_else(|| Value::Object(Map::new()));
            check_refs(&args, index)?;
            Ok((op, args))
        })
        .collect()
}

fn reference(value: &Map<String, Value>) -> Option<Result<(usize, &str), ()>> {
    let step = value.get("$step")?;
    let path = match value.get("path") {
        None => "",
        Some(Value::String(path)) => path.as_str(),
        Some(_) => return Some(Err(())),
    };
    let extra = value.keys().any(|key| key != "$step" && key != "path");
    Some(step.as_u64().and_then(|n| usize::try_from(n).ok()).filter(|_| !extra).map(|n| (n, path)).ok_or(()))
}

fn bad_ref(index: usize) -> OpError {
    OpError::invalid(format!("app.batch: step {index} refers to a step that has not run"))
}

fn check_refs(args: &Value, index: usize) -> Result<(), OpError> {
    match args {
        Value::Object(fields) => match reference(fields) {
            Some(Ok((step, _))) if step < index => Ok(()),
            Some(_) => Err(bad_ref(index)),
            None => fields.values().try_for_each(|value| check_refs(value, index)),
        },
        Value::Array(items) => items.iter().try_for_each(|value| check_refs(value, index)),
        _ => Ok(()),
    }
}

fn fill(args: Value, results: &[Value], index: usize) -> Result<Value, OpError> {
    match args {
        Value::Object(fields) => match reference(&fields) {
            Some(Ok((step, path))) => results.get(step).and_then(|result| result.pointer(path)).cloned().ok_or_else(|| bad_ref(index)),
            Some(Err(())) => Err(bad_ref(index)),
            None => {
                fields.into_iter().map(|(key, value)| Ok((key, fill(value, results, index)?))).collect::<Result<Map<_, _>, _>>().map(Value::Object)
            }
        },
        Value::Array(items) => items.into_iter().map(|value| fill(value, results, index)).collect::<Result<Vec<_>, _>>().map(Value::Array),
        other => Ok(other),
    }
}

fn adapter_step<H: AppHost>(host: &H, caller: &Caller, grants: &dyn Grants, id: String, args: Value) -> Result<Call, OpError> {
    let spec = host.adapter_ops().iter().find(|spec| spec.id == id).ok_or_else(|| OpError::not_found(&format!("operation {id}")))?;
    authorize(caller, grants, &(spec.requires)(&args))?;
    Ok(Call::Adapter { id, args })
}

pub(super) fn run<H: AppHost>(host: &mut H, caller: &Caller, grants: &dyn Grants, steps: Vec<Call>) -> Result<Value, OpError> {
    host.begin(&caller.label)?;
    let mut results = Vec::with_capacity(steps.len());
    for (index, step) in steps.into_iter().enumerate() {
        let step = match step {
            Call::Run { id, args } => fill(args, &results, index).map(|args| Call::Run { id, args }),
            Call::Adapter { id, args } => fill(args, &results, index).and_then(|args| adapter_step(host, caller, grants, id, args)),
            other => Ok(other),
        };
        match step.and_then(|step| run_one(host, step)) {
            Ok(result) => results.push(result),
            Err(error) => {
                host.abort();
                return Err(OpError::new(error.code, format!("app.batch step {index}: {}", error.message)));
            }
        }
    }
    host.commit();
    Ok(Value::Array(results))
}
