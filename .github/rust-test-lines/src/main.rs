// Read PR blobs as data only. Never build the code being counted.
use std::{error::Error, process::Command};
use syn::spanned::Spanned;
use syn::visit::{self, Visit};
use syn::{Attribute, Ident, ImplItem, Item};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

// One entry per source line, including blank lines inside test modules.
struct Tests(Vec<bool>);

impl Tests {
    fn parse(source: &str) -> Result<Self> {
        let mut tests = Self(vec![false; source.lines().count()]);
        let file = syn::parse_file(source)?;
        if test_only(&file.attrs) {
            tests.0.fill(true);
        } else {
            tests.visit_file(&file);
        }
        Ok(tests)
    }

    fn mark(&mut self, item: &impl Spanned) {
        let span = item.span();
        self.0[span.start().line - 1..span.end().line].fill(true);
    }
}

// Shared code such as cfg(any(test, target_arch = "wasm32")) stays Code.
fn test_only(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|a| {
        a.path().is_ident("test")
            || (a.path().is_ident("cfg") && a.parse_args::<Ident>().is_ok_and(|id| id == "test"))
    })
}

impl<'ast> Visit<'ast> for Tests {
    fn visit_item(&mut self, item: &'ast Item) {
        let attrs = match item {
            Item::Const(i) => &i.attrs,
            Item::Enum(i) => &i.attrs,
            Item::ExternCrate(i) => &i.attrs,
            Item::Fn(i) => &i.attrs,
            Item::ForeignMod(i) => &i.attrs,
            Item::Impl(i) => &i.attrs,
            Item::Macro(i) => &i.attrs,
            Item::Mod(i) => &i.attrs,
            Item::Static(i) => &i.attrs,
            Item::Struct(i) => &i.attrs,
            Item::Trait(i) => &i.attrs,
            Item::TraitAlias(i) => &i.attrs,
            Item::Type(i) => &i.attrs,
            Item::Union(i) => &i.attrs,
            Item::Use(i) => &i.attrs,
            _ => return,
        };
        if test_only(attrs) {
            self.mark(item);
        } else {
            visit::visit_item(self, item);
        }
    }

    fn visit_impl_item(&mut self, item: &'ast ImplItem) {
        let attrs = match item {
            ImplItem::Const(i) => &i.attrs,
            ImplItem::Fn(i) => &i.attrs,
            ImplItem::Macro(i) => &i.attrs,
            ImplItem::Type(i) => &i.attrs,
            _ => return,
        };
        if test_only(attrs) {
            self.mark(item);
        } else {
            visit::visit_impl_item(self, item);
        }
    }
}

fn git(args: &[&str]) -> Result<String> {
    let output = Command::new("git").args(args).output()?;
    if !output.status.success() {
        return Err("cannot read git objects".into());
    }
    Ok(String::from_utf8(output.stdout)?)
}

// Empty revision means a whole file was added or deleted.
fn read(revision: &str) -> Result<Vec<bool>> {
    if revision.is_empty() {
        return Ok(Vec::new());
    }
    Ok(Tests::parse(&git(&["cat-file", "blob", revision])?)?.0)
}

fn count(lines: &[bool]) -> usize {
    lines.iter().filter(|&&is_test| is_test).count()
}

// With zero context each hunk header gives the exact deleted and added ranges.
fn changed(lines: &[bool], range: &str) -> Result<usize> {
    let (start, len) = range[1..].split_once(',').unwrap_or((&range[1..], "1"));
    let len = len.parse::<usize>()?;
    if len == 0 {
        return Ok(0);
    }
    let start = start.parse::<usize>()? - 1;
    Ok(count(&lines[start..start + len]))
}

fn diff_counts(before: &[bool], after: &[bool], diff: &str) -> Result<(usize, usize)> {
    let (mut added, mut deleted) = (0, 0);
    for header in diff.lines().filter_map(|line| line.strip_prefix("@@ ")) {
        let mut ranges = header.split_whitespace();
        deleted += changed(before, ranges.next().ok_or("missing old range")?)?;
        added += changed(after, ranges.next().ok_or("missing new range")?)?;
    }
    Ok((added, deleted))
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    let (old, new) = (&args[1], &args[2]);
    let before = read(old)?;
    let after = read(new)?;
    let (added, deleted) = if old.is_empty() || new.is_empty() {
        (count(&after), count(&before))
    } else {
        let diff = git(&[
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
            "-U0",
            old,
            new,
        ])?;
        diff_counts(&before, &after, &diff)?
    };
    println!("{added} {deleted}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_entire_modules_once_and_stops_at_their_end() {
        let source = r##"// #[test]
#[cfg(test)]
mod checks {
    fn helper() {}

    #[test]
    fn check() { let _ = r#"}"#; }
}
#[cfg(any(test, target_arch = "wasm32"))]
fn shared() {}
"##;
        let tests = Tests::parse(source).unwrap();
        assert_eq!(count(&tests.0), 7);
        assert!(tests.0[1..8].iter().all(|&line| line));
    }

    #[test]
    fn counts_standalone_tests_and_test_only_items() {
        let source = "#[cfg(test)] use a::b;\nimpl T {\n#[cfg(test)]\nfn helper() {}\n}\n#[test]\n#[ignore]\nfn check() {}";
        assert_eq!(count(&Tests::parse(source).unwrap().0), 6);
        assert_eq!(
            count(&Tests::parse("#![cfg(test)]\nfn helper() {}").unwrap().0),
            2
        );
        assert!(Tests::parse("#[test] fn unfinished(").is_err());
    }

    #[test]
    fn uses_each_sides_line_numbers_even_when_attributes_are_outside_the_diff() {
        let before = Tests::parse("#[test]\nfn check() {\n    old();\n}\nfn code() {}").unwrap();
        let after =
            Tests::parse("fn first() {}\n#[test]\nfn check() {\n    new();\n    extra();\n}")
                .unwrap();
        let diff = "@@ -0,0 +1 @@\n+fn first() {}\n@@ -3 +4,2 @@ fn check() {\n-old();\n+new();\n+extra();\n@@ -5 +6,0 @@\n-fn code() {}";
        assert_eq!(diff_counts(&before.0, &after.0, diff).unwrap(), (2, 1));
    }
}
