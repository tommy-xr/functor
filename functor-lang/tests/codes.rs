//! Diagnostic codes are an interface: these pin their spelling, and keep
//! docs/diagnostics.md's table equal to the enum.

use functor_lang::Code;

#[test]
fn names_are_unique_dotted_kebab_case() {
    let mut names: Vec<&str> = Code::ALL.iter().map(|code| code.as_str()).collect();
    for name in &names {
        let (area, rest) = name.split_once('.').expect("area.name");
        let kebab = |part: &str| {
            part.split('-')
                .all(|word| !word.is_empty() && word.bytes().all(|b| b.is_ascii_lowercase()))
        };
        assert!(kebab(area) && kebab(rest), "{name}");
    }
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), Code::ALL.len(), "two codes share a name");
}

/// Regenerate with `UPDATE_GOLDENS=1 cargo test -p functor-lang --test codes`.
#[test]
fn the_published_table_lists_every_code() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../docs/diagnostics.md");
    let doc = std::fs::read_to_string(path).unwrap().replace("\r\n", "\n");
    let (start, end) = ("<!-- codes: generated -->\n", "<!-- /codes -->");
    let from = doc.find(start).expect("start marker") + start.len();
    let to = doc.find(end).expect("end marker");
    let table: String = std::iter::once("| Code | Means |\n| --- | --- |\n".to_string())
        .chain(Code::ALL.iter().map(|code| format!("| `{code}` | {} |\n", code.meaning())))
        .collect();
    if std::env::var_os("UPDATE_GOLDENS").is_some() {
        std::fs::write(path, format!("{}{table}{}", &doc[..from], &doc[to..])).unwrap();
        return;
    }
    assert_eq!(&doc[from..to], table, "run UPDATE_GOLDENS=1 cargo test -p functor-lang --test codes");
}
