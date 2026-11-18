use craft_native::{Event, Hello, Host, json};

fn handle(host: &mut Host, hello: &Hello, event: Event) -> Result<(), String> {
    let Event::Command { id } = event else { return Ok(()) };
    host.call("hello.seen", json!({ "app": hello.app, "contracts": hello.contracts, "command": id })).map(|_| ()).map_err(|e| e.to_string())
}

fn main() -> std::process::ExitCode {
    craft_native::run(handle)
}
