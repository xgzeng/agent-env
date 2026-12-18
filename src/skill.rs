//! Skill definitions, documentation, and directory hashing.

mod doc;
pub mod hash;

pub use doc::{SkillDoc, parse_skill_md, parse_skill_md_str};

use std::path::PathBuf;

/// A skill available for deployment to coding agents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skill {
    pub name: String,
    pub description: Option<String>,
    pub path: PathBuf,
    pub tags: Vec<String>,
    pub source_type: Option<String>,
    pub source_ref: Option<String>,
}
