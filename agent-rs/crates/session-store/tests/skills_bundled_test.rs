//! Bundled skill packages (`agent-rs/skills/*/SKILL.md`) must be discoverable by
//! `session_store::skills::SkillRegistry`: frontmatter parses into name +
//! description, bodies read back non-empty, and the prompt index lists every
//! skill. Paths are built from `CARGO_MANIFEST_DIR` (relative) so the test
//! carries no machine-local absolute paths.

use std::path::PathBuf;

use session_store::skills::SkillRegistry;

const EXPECTED_SKILLS: [&str; 3] = ["termux-basics", "browser-automation", "apk-toolkit"];

fn bundled_skills_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../skills")
}

#[test]
fn bundled_skills_discover_parse_and_index() {
    let dir = bundled_skills_dir();
    assert!(dir.is_dir(), "bundled skills directory must exist: {dir:?}");

    let mut registry = SkillRegistry::new(PathBuf::new(), vec![dir], vec![]);
    registry.discover().expect("skill discovery must succeed");
    assert_eq!(
        registry.len(),
        EXPECTED_SKILLS.len(),
        "expected every bundled skill to be discovered"
    );

    for name in EXPECTED_SKILLS {
        let info = registry.get(name).expect("skill discovered");
        assert!(!info.name.is_empty(), "{name}: empty name");
        assert!(
            !info.description.is_empty(),
            "{name}: frontmatter description missing"
        );
        let body = registry.read_content(name).expect("skill body readable");
        assert!(!body.trim().is_empty(), "{name}: body is empty");
    }

    let index = registry.index_text();
    for name in EXPECTED_SKILLS {
        assert!(
            index
                .lines()
                .any(|line| line.starts_with(&format!("- {name}: "))),
            "index text is missing skill {name}"
        );
    }
}
