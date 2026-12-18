//! Reading and parsing skill documentation.

use std::fs;
use std::path::Path;

/// Parsed `SKILL.md` metadata and Markdown body for skill previews.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SkillDoc {
    pub exists: bool,
    pub frontmatter: Vec<(String, String)>,
    pub body: String,
}

/// Parses `<dir>/SKILL.md` into YAML frontmatter key/value pairs and markdown body.
pub fn parse_skill_md(dir: &Path) -> SkillDoc {
    let path = dir.join("SKILL.md");
    let Ok(raw) = fs::read_to_string(&path) else {
        return SkillDoc::default();
    };
    parse_skill_md_str(&raw)
}

/// Parses a `SKILL.md` string into frontmatter key/value pairs and markdown body.
pub fn parse_skill_md_str(raw: &str) -> SkillDoc {
    let normalized = raw.replace("\r\n", "\n");
    let mut lines = normalized.split('\n');
    if lines.next().map(str::trim_end) != Some("---") {
        return SkillDoc {
            exists: true,
            frontmatter: Vec::new(),
            body: normalized,
        };
    }

    let mut fm_lines = Vec::new();
    let mut closed = false;
    let mut body_lines = Vec::new();
    for line in lines {
        if !closed && line.trim_end() == "---" {
            closed = true;
            continue;
        }
        if closed {
            body_lines.push(line);
        } else {
            fm_lines.push(line);
        }
    }

    if !closed {
        return SkillDoc {
            exists: true,
            frontmatter: Vec::new(),
            body: normalized,
        };
    }

    let mut frontmatter: Vec<(String, String)> = Vec::new();
    for line in fm_lines {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = line.split_once(':')
            && !line.starts_with(' ')
            && !line.starts_with('\t')
        {
            let key = k.trim().to_string();
            let val = v.trim().trim_matches('"').trim_matches('\'').to_string();
            frontmatter.push((key, val));
        } else if let Some((_, last_val)) = frontmatter.last_mut() {
            if !last_val.is_empty() {
                last_val.push(' ');
            }
            last_val.push_str(trimmed);
        }
    }

    let body = body_lines.join("\n").trim_start_matches('\n').to_string();
    SkillDoc {
        exists: true,
        frontmatter,
        body,
    }
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;

    use super::{parse_skill_md, parse_skill_md_str};

    #[test]
    fn parse_skill_md_extracts_frontmatter_and_body() {
        let tmp = TempDir::new().unwrap();
        assert!(!parse_skill_md(tmp.path()).exists);

        let raw = "---\nname: rust-review\ndescription: \"Review Rust code\"\n---\n\n# Heading\nBody text.\n";
        let doc = parse_skill_md_str(raw);
        assert!(doc.exists);
        assert_eq!(
            doc.frontmatter,
            vec![
                ("name".to_string(), "rust-review".to_string()),
                ("description".to_string(), "Review Rust code".to_string()),
            ]
        );
        assert_eq!(doc.body, "# Heading\nBody text.\n");
    }
}
