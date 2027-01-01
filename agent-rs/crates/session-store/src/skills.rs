//! Skill discovery (`SKILL.md`), prompt templates and agent instruction
//! files (`AGENTS.md` / `CLAUDE.md`) — design 6.3.2 / 11.1.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use walkdir::WalkDir;

use crate::error::StoreResult;

/// One discovered skill package.
#[derive(Debug, Clone)]
pub struct SkillInfo {
    /// Skill name from frontmatter (falls back to the package directory name).
    pub name: String,
    /// One-line description from frontmatter.
    pub description: String,
    /// Absolute path to the `SKILL.md` file.
    pub path: PathBuf,
}

/// Discovered skill registry. Only the index is held in memory; skill bodies
/// are read on demand (progressive disclosure, design 6.3.2).
#[derive(Debug, Clone, Default)]
pub struct SkillRegistry {
    skills: BTreeMap<String, SkillInfo>,
    dirs: Vec<PathBuf>,
}

impl SkillRegistry {
    /// Build a registry over the user-level skills dir, bundled skill dirs and
    /// any extra directories from `settings.skillsExtraDirs`.
    pub fn new(global_dir: PathBuf, bundled_dirs: Vec<PathBuf>, extra_dirs: Vec<String>) -> Self {
        let mut dirs = Vec::new();
        dirs.push(global_dir);
        dirs.extend(bundled_dirs);
        dirs.extend(extra_dirs.into_iter().map(PathBuf::from));
        Self {
            skills: BTreeMap::new(),
            dirs,
        }
    }

    /// Scan all registered directories for `<skill>/SKILL.md` and parse their
    /// frontmatter. Later directories do not override an already registered
    /// skill of the same name.
    pub fn discover(&mut self) -> StoreResult<()> {
        for dir in &self.dirs {
            if !dir.is_dir() {
                continue;
            }
            for entry in WalkDir::new(dir)
                .max_depth(2)
                .into_iter()
                .filter_map(Result::ok)
            {
                let path = entry.path();
                if path.file_name().and_then(|n| n.to_str()) != Some("SKILL.md") {
                    continue;
                }
                let text = match fs::read_to_string(path) {
                    Ok(t) => t,
                    Err(_) => continue,
                };
                let (meta, _body) = parse_skill_markdown(&text);
                let name = meta.name.unwrap_or_else(|| {
                    path.parent()
                        .and_then(|p| p.file_name())
                        .and_then(|n| n.to_str())
                        .unwrap_or("unnamed")
                        .to_string()
                });
                let description = meta.description.unwrap_or_default();
                if self.skills.contains_key(&name) {
                    continue;
                }
                self.skills.insert(
                    name.clone(),
                    SkillInfo {
                        name,
                        description,
                        path: path.to_path_buf(),
                    },
                );
            }
        }
        Ok(())
    }

    /// Look up a skill by name.
    pub fn get(&self, name: &str) -> Option<&SkillInfo> {
        self.skills.get(name)
    }

    /// Read the raw `SKILL.md` body of a skill (lazy, on demand).
    pub fn read_content(&self, name: &str) -> Option<String> {
        let info = self.get(name)?;
        fs::read_to_string(&info.path).ok()
    }

    /// Index text for the `<skills>` prompt block: one line per skill,
    /// `- {name}: {description} — {absolute path}` (design 6.3.2).
    pub fn index_text(&self) -> String {
        self.skills
            .values()
            .map(|s| {
                let desc = if s.description.is_empty() {
                    String::from("(no description)")
                } else {
                    s.description.clone()
                };
                format!("- {}: {} — {}", s.name, desc, s.path.display())
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Number of discovered skills.
    pub fn len(&self) -> usize {
        self.skills.len()
    }

    /// Whether no skills were discovered.
    pub fn is_empty(&self) -> bool {
        self.skills.is_empty()
    }
}

#[derive(Default)]
struct SkillMeta {
    name: Option<String>,
    description: Option<String>,
}

/// Parse the simple `---` YAML-ish frontmatter (no YAML crate needed):
/// leading `---` line, `key: value` lines, closing `---` line.
fn parse_skill_markdown(text: &str) -> (SkillMeta, &str) {
    let mut meta = SkillMeta::default();
    let body = text;
    let lines: Vec<&str> = text.lines().collect();
    if lines.first().copied() != Some("---") {
        return (meta, body);
    }
    let mut closing = None;
    for (i, line) in lines.iter().enumerate().skip(1) {
        if line.trim() == "---" {
            closing = Some(i);
            break;
        }
        if let Some((key, value)) = line.split_once(':') {
            let key = key.trim();
            let value = strip_quotes(value.trim());
            match key {
                "name" => meta.name = Some(value.to_string()),
                "description" => meta.description = Some(value.to_string()),
                _ => {}
            }
        }
    }
    if let Some(closing) = closing {
        let body_start = text
            .match_indices('\n')
            .nth(closing)
            .map(|(i, _)| i + 1)
            .unwrap_or(text.len());
        (meta, &text[body_start..])
    } else {
        (meta, body)
    }
}

fn strip_quotes(value: &str) -> &str {
    let v = value.trim();
    if (v.starts_with('"') && v.ends_with('"') && v.len() >= 2)
        || (v.starts_with('\'') && v.ends_with('\'') && v.len() >= 2)
    {
        &v[1..v.len() - 1]
    } else {
        v
    }
}

/// A loaded prompt template.
#[derive(Debug, Clone)]
pub struct PromptTemplate {
    /// Template file stem (without `.md`).
    pub name: String,
    /// Raw template text with `{{var}}` placeholders.
    pub raw: String,
}

/// Load all `*.md` templates from a directory (missing directory → empty).
pub fn load_templates(dir: &Path) -> Vec<PromptTemplate> {
    let mut templates = Vec::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return templates;
    };
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("md") {
            continue;
        }
        let Ok(raw) = fs::read_to_string(&path) else {
            continue;
        };
        let name = path
            .file_stem()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_string();
        templates.push(PromptTemplate { name, raw });
    }
    templates.sort_by(|a, b| a.name.cmp(&b.name));
    templates
}

/// Extract unique placeholder names in order of appearance.
pub fn extract_vars(text: &str) -> Vec<String> {
    let mut vars: Vec<String> = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i + 1 < bytes.len() {
        if bytes[i] == b'{' && bytes[i + 1] == b'{' {
            if let Some(end) = text[i + 2..].find("}}") {
                let inside = text[i + 2..i + 2 + end].trim();
                if !inside.is_empty()
                    && inside.chars().all(|c| c.is_alphanumeric() || c == '_')
                    && !vars.iter().any(|v| v == inside)
                {
                    vars.push(inside.to_string());
                }
                i = i + 2 + end + 2;
                continue;
            }
        }
        i += 1;
    }
    vars
}

/// Render a template, replacing every `{{var}}` with the matching value.
/// Missing variables are replaced with an empty string.
pub fn render(text: &str, vars: &BTreeMap<String, String>) -> String {
    let mut out = String::with_capacity(text.len());
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if i + 1 < bytes.len() && bytes[i] == b'{' && bytes[i + 1] == b'{' {
            if let Some(end) = text[i + 2..].find("}}") {
                let name = text[i + 2..i + 2 + end].trim().to_string();
                let value = vars.get(&name).cloned().unwrap_or_default();
                out.push_str(&value);
                i = i + 2 + end + 2;
                continue;
            }
        }
        out.push(bytes[i] as char);
        i += 1;
    }
    out
}

/// Discover instruction files: walk up from `cwd` to the root, collecting
/// `AGENTS.md` then `CLAUDE.md` per directory, then append the global
/// `AGENTS.md`. Duplicates are removed, order preserved.
pub fn discover_agent_files(cwd: &Path, global_agents_md: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = Vec::new();
    let mut seen: Vec<PathBuf> = Vec::new();

    let mut current = cwd.to_path_buf();
    loop {
        for name in ["AGENTS.md", "CLAUDE.md"] {
            let candidate = current.join(name);
            if candidate.is_file() && !seen.contains(&candidate) {
                seen.push(candidate.clone());
                found.push(candidate);
            }
        }
        if !current.pop() {
            break;
        }
    }

    if global_agents_md.is_file() && !seen.iter().any(|p| p == global_agents_md) {
        found.push(global_agents_md.to_path_buf());
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn frontmatter_parse() {
        let text = concat!(
            "---\n",
            "name: termux-basics\n",
            "description: \"Termux survival tips\"\n",
            "---\n",
            "# Body\n",
            "skill content here\n"
        );
        let (meta, body) = parse_skill_markdown(text);
        assert_eq!(meta.name.as_deref(), Some("termux-basics"));
        assert_eq!(meta.description.as_deref(), Some("Termux survival tips"));
        assert!(body.contains("# Body"));
    }

    #[test]
    fn registry_discovers_skills_and_index() {
        let dir = tempfile::tempdir().unwrap();
        let skill_dir = dir.path().join("skills");
        fs::create_dir_all(skill_dir.join("alpha")).unwrap();
        fs::write(
            skill_dir.join("alpha/SKILL.md"),
            "---\nname: alpha\ndescription: First skill\n---\nbody\n",
        )
        .unwrap();
        fs::create_dir_all(skill_dir.join("beta")).unwrap();
        fs::write(
            skill_dir.join("beta/SKILL.md"),
            "---\nname: beta\ndescription: Second skill\n---\nbody\n",
        )
        .unwrap();

        let mut registry = SkillRegistry::new(skill_dir.clone(), vec![], vec![]);
        registry.discover().unwrap();
        assert_eq!(registry.len(), 2);
        assert!(registry.get("alpha").unwrap().description == "First skill");

        let index = registry.index_text();
        assert!(index
            .lines()
            .any(|l| l.starts_with("- alpha: First skill —")));
        assert!(registry.read_content("beta").unwrap().contains("body"));
    }

    #[test]
    fn template_vars_and_render() {
        let raw = "Hello {{name}}, env {{env_var}}!";
        let vars = extract_vars(raw);
        assert_eq!(vars, vec!["name", "env_var"]);

        let mut map = BTreeMap::new();
        map.insert("name".to_string(), "Pi".to_string());
        // env_var intentionally missing
        let out = render(raw, &map);
        assert_eq!(out, "Hello Pi, env !");
    }

    #[test]
    fn agent_files_walk_up_and_global() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("a").join("b");
        fs::create_dir_all(&project).unwrap();
        fs::write(project.join("AGENTS.md"), "local").unwrap();
        fs::write(dir.path().join("a/CLAUDE.md"), "parent").unwrap();
        let global = dir.path().join("AGENTS.md");
        fs::write(&global, "global").unwrap();

        let files = discover_agent_files(&project, &global);
        assert!(files.contains(&project.join("AGENTS.md")));
        assert!(files.contains(&dir.path().join("a/CLAUDE.md")));
        assert!(files.contains(&global));
        // order: local first, global last
        assert_eq!(files.last().unwrap(), &global);
    }
}
