//! MCP server definitions, connection probes, inspection, and health monitoring.

pub mod health;
pub mod probe;
mod server;

pub use server::{Connection, McpServer, McpTransportType, valid_id};
