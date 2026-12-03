use crate::EastExpress;
use openidea_plugin::{Error, Invocation, McpProvider};
include!(concat!(env!("OUT_DIR"), "/mcp_routes.rs"));
impl McpProvider for EastExpress {
    fn call(&mut self, tool: &str, arguments: &str, _: &Invocation) -> Result<String, Error> {
        ROUTES.binary_search(&tool).map_err(|_| Error::NotFound(tool.into()))?;
        let input = serde_json::from_str(arguments).map_err(|e| Error::Invalid(e.to_string()))?;
        Ok(self.core.call(tool, input)?.to_string())
    }
}
