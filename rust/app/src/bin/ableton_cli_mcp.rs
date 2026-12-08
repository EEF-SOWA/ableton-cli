#[path = "../command_registry.rs"]
#[allow(dead_code)]
mod command_registry;

#[path = "../mcp/mod.rs"]
mod mcp;

use std::process::ExitCode;

fn main() -> ExitCode {
    mcp::server::main()
}
