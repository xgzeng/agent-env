//! MCP protocol, health checks, and native deployment.

pub mod capabilities;
pub mod commands;
pub mod exec;
pub mod health;
pub mod journal;
pub mod paths;
pub mod plan;
pub mod probe;
pub(crate) mod strict_json;
