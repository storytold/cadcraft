use super::args::SendArgs;
use super::error::{CliError, Result};
use super::output::Streams;
use cadcraft_mcp::Backend;

/// `send`: one control request to the running app, through the MCP bridge's client. The app proves
/// it holds this account's control token before it is sent anything. When a reply is lost, a request
/// that may have run is not sent again, unless the client counts it as one that only reads.
pub(crate) fn send(a: &SendArgs, io: &mut Streams) -> Result {
    let r = cadcraft_mcp::Remote::lazy(&a.addr, false)
        .call(&a.method, a.params.clone())
        .map_err(|error| CliError::Send { method: a.method.clone(), error })?;
    if !r.is_null() {
        io.outln(format_args!("{r}"));
    }
    Ok(())
}
