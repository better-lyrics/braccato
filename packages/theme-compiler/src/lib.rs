mod compile;
mod conflict;
pub mod describe;
mod diagnostic;
mod expression;
mod motion;
mod paint;
mod parser;
mod schema;
mod scope;

use diagnostic::{error, Message};
use serde::Serialize;

#[derive(Serialize, Default)]
pub struct Compiled {
    pub rules: Vec<compile::Rule>,
    pub blocks: Vec<Replacement>,
    pub errors: Vec<Message>,
    pub warnings: Vec<Message>,
}
#[derive(Serialize)]
pub struct Replacement {
    pub from: usize,
    pub to: usize,
    pub css: String,
}

pub fn compile(source: &str) -> Compiled {
    let mut out = Compiled::default();
    let mut compiler = compile::Compiler::default();
    let mut last = 0;
    let mut units = 0;
    let mut bytes = 0;
    match parser::parse(source, false) {
        Ok(doc) => {
            for block in doc.blocks {
                let css = compiler.block(&block, &scope::Scope::default(), None, &[]);
                bytes += css.len();
                if bytes > 1_048_576 {
                    compiler.issues.push(error(
                        &block.span,
                        "LY005",
                        "Compiled theme exceeds 1 MiB",
                    ));
                    break;
                }
                let from = units + source[last..block.span.start].encode_utf16().count();
                let to = from + source[block.span.start..block.end].encode_utf16().count();
                out.blocks.push(Replacement { from, to, css });
                last = block.end;
                units = to;
            }
        }
        Err(e) => compiler.issues.push(e),
    }
    out.warnings = compiler
        .warnings
        .iter()
        .map(|e| e.message(source))
        .collect();
    let mut layered = std::collections::BTreeSet::new();
    for rule in &mut compiler.rules {
        for target in ["line", "word", "syllable", "letter"] {
            let key = format!("--blyrics-{target}-layers");
            if rule.values.contains_key(&key) {
                layered.insert(target);
            } else if layered.contains(target)
                && rule
                    .values
                    .contains_key(&format!("--blyrics-{target}-animation"))
            {
                rule.values.insert(key, String::new());
            }
        }
    }
    out.rules = compiler.rules;
    out.errors = compiler.issues.iter().map(|e| e.message(source)).collect();
    out
}

pub fn completions(source: &str, token: &str) -> Vec<&'static str> {
    let Ok(doc) = parser::parse(source, true) else {
        return vec![];
    };
    candidates(&doc, token)
}

fn path(doc: &parser::Document) -> Vec<&str> {
    doc.cursor
        .iter()
        .skip(1)
        .filter(|v| !v.starts_with("when "))
        .map(|s| match s.as_str() {
            "word:active" => "word",
            s => s,
        })
        .collect()
}

fn candidates(doc: &parser::Document, token: &str) -> Vec<&'static str> {
    if !doc.cursor.is_empty() && doc.pending.starts_with("when ") {
        return scope::CONDITIONS.to_vec();
    }
    if doc.cursor.is_empty() {
        return vec![];
    }
    let path = path(doc);
    if doc.pending != token {
        if let Some((key, _)) = doc.pending.split_once(':') {
            let key = key.trim();
            let section = path.join(" ");
            if (section == "background"
                && matches!(key, "auto-dim" | "audio-reactive" | "show-on-browse-pages"))
                || (section == "background video" && matches!(key, "enabled" | "audio-reactive"))
            {
                return vec!["true", "false"];
            }
            if section.starts_with("background ") || section == "media video" {
                return if key == "framerate" && section.ends_with(" video") {
                    vec!["native"]
                } else {
                    vec![]
                };
            }
            if key.ends_with("easing") {
                return schema::EASINGS
                    .iter()
                    .flat_map(|g| g.names.split_ascii_whitespace())
                    .collect();
            }
            let composable = motion::FRAME.contains(&key) && !paint::exclusive(key);
            let stop = path
                .first()
                .is_some_and(|name| name.starts_with("@keyframes "));
            let target = if stop {
                "letter"
            } else {
                path.first().copied().unwrap_or("line")
            };
            let formulas = |target: &str, combine: bool| {
                expression::inputs(target)
                    .chain(schema::math_functions())
                    .chain(combine.then_some("combine"))
                    .collect::<Vec<_>>()
            };
            let known = schema::fields(&section).iter().any(|(k, _)| *k == key);
            if paint::COLORS.contains(&key) && (stop || known) {
                return if doc.pending.contains("mix-color(") {
                    formulas(target, false)
                } else if stop {
                    vec!["mix-color"]
                } else {
                    std::iter::once("mix-color")
                        .chain(compile::ALBUM_COLORS.iter().map(|c| c.0))
                        .chain(compile::video_inputs(&section, key).iter().copied())
                        .collect()
                };
            }
            if stop && (composable || paint::accepts(key)) {
                return formulas(target, composable);
            }
            if paint::axis(key) {
                return formulas(path.first().copied().unwrap_or("line"), false);
            }
            if !known {
                return vec![];
            }
            if schema::accepts_color(key) {
                return compile::ALBUM_COLORS
                    .iter()
                    .map(|c| c.0)
                    .chain(compile::video_inputs(&section, key).iter().copied())
                    .collect();
            }
            if let Some(target) = path.first() {
                let can_animate = (path.len() == 1
                    && paint::motion_target(target)
                    && (motion::FRAME.contains(&key)
                        || matches!(key, "animation" | "animation-timeline" | "glow-radius")))
                    || ((*target == "line" && (path.len() == 1 || path.get(1) == Some(&"focus")))
                        && compile::LINE_EFFECTS.contains(&key));
                if can_animate || matches!(*target, "instrumental" | "scroll" | "word" | "line") {
                    let target = match section.as_str() {
                        "word pulse" => "letter",
                        "word" | "word glow" | "word highlight" if !can_animate => "syllable",
                        _ => target,
                    };
                    let combine =
                        composable && (path.len() == 1 || section.starts_with("line focus"));
                    let mut items = formulas(target, combine);
                    items.extend_from_slice(compile::video_inputs(&section, key));
                    return items;
                }
            }
        }
        return vec![];
    }
    if path.is_empty() {
        let mut names = schema::ROOT.to_vec();
        names.push("when");
        return names;
    }
    if path[0].starts_with("singer(") {
        return schema::SINGER.to_vec();
    }
    if path[0].starts_with("@keyframes ") {
        return if path.len() == 1 {
            vec!["from", "to"]
        } else {
            motion::FRAME.to_vec()
        };
    }
    schema::fields(&path.join(" "))
        .iter()
        .map(|(name, _)| *name)
        .collect()
}

#[cfg(target_arch = "wasm32")]
mod wasm {
    use wasm_bindgen::prelude::*;
    #[wasm_bindgen]
    pub fn compile_lyrics(source: &str) -> Result<JsValue, JsValue> {
        serde::Serialize::serialize(
            &super::compile(source),
            &serde_wasm_bindgen::Serializer::json_compatible(),
        )
        .map_err(Into::into)
    }
    #[wasm_bindgen]
    pub fn describe_lyrics(source: &str, offset: usize) -> Result<JsValue, JsValue> {
        Ok(serde_wasm_bindgen::to_value(&super::describe::hover(
            source, offset,
        ))?)
    }
    #[wasm_bindgen]
    pub fn complete_lyrics(source: &str, token: &str, suffix: &str) -> Result<JsValue, JsValue> {
        Ok(serde_wasm_bindgen::to_value(&super::describe::options(
            source, token, suffix,
        ))?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn structure_inputs_follow_the_target() {
        let names = [
            ("line", &["line.words"][..]),
            (
                "word",
                &["word.index", "word.syllables", "word.letters"][..],
            ),
            ("syllable", &["syllable.index", "syllable.letters"][..]),
            (
                "letter",
                &["letter.index", "letter.syllable-index", "letter.duration"][..],
            ),
        ];
        for (depth, (target, _)) in names.iter().enumerate() {
            let prefix = format!("@lyrics {{ {target} {{ scale: ");
            let options = completions(&prefix, "");
            for (level, (_, inputs)) in names.iter().enumerate() {
                for input in *inputs {
                    let result = compile(&format!("{prefix}1 + {input} * 0.01; }} }}"));
                    assert_eq!(result.errors.is_empty(), level <= depth, "{target} {input}");
                    assert_eq!(options.contains(input), level <= depth, "{target} {input}");
                }
            }
        }
        let result = compile("@lyrics { letter { scale: letter.syllable-index-1; } }");
        assert!(result.blocks[0].css.contains("letter.syllable-index 1 sub"));
    }

    #[test]
    fn seconds_names_offer_whole_declaration_fixes() {
        for &(old, new) in schema::OLD_TIMES {
            let path = if new == "early" { "scroll" } else { "panel" };
            let declaration = format!("{old}: 0.67");
            let src = format!("/* 🎵 */ @lyrics {{ {path} {{ {declaration}; }} }}");
            let offset = src[..src.find(old).unwrap()].encode_utf16().count();
            let result = compile(&src);
            let issue = &result.errors[0];
            assert_eq!((issue.from, issue.to), (offset, offset + declaration.len()));
            let replacement = format!("{new}: 670ms");
            assert_eq!(issue.replacement.as_ref(), Some(&replacement));
            assert_eq!(describe::hover(&src, offset + 1).unwrap().docs.label, new);
            for t in ["670", "670ms", "0.67s"] {
                let fixed = compile(&src.replace(&declaration, &format!("{new}: {t}")));
                assert!(fixed.errors.is_empty(), "{new}");
                assert!(fixed.blocks[0].css.contains(" = 0.67;"));
            }
        }
    }

    #[test]
    fn removed_names_offer_exact_editor_replacements() {
        for (old, new) in [
            ("cluster", "letter"),
            ("cluster.index", "letter.index"),
            ("cluster.count", "word.letters"),
            ("cluster.progress", "letter.progress"),
            ("cluster.duration", "letter.duration"),
            ("letter.count", "syllable.letters"),
        ] {
            let field = if old == "cluster" {
                "cluster { scale: 1; }".to_owned()
            } else {
                format!("letter {{ scale: combine(1 + {old} * 0.1); }}")
            };
            let source = format!("/* 🎶 */ @lyrics {{ {field} }}");
            let report = &compile(&source).errors[0];
            assert_eq!(report.replacement.as_deref(), Some(new));
            let fixed = source.replace(old, new);
            assert!(compile(&fixed).errors.is_empty(), "{fixed}");
            assert_eq!(
                report.from,
                source.split(old).next().unwrap().encode_utf16().count()
            );
            assert_eq!(report.to, report.from + old.len());
        }
        let source = "@lyrics { word { pulse { scope : /* target */ cluster; } } }";
        let report = &compile(source).errors[0];
        assert_eq!(report.replacement.as_deref(), Some("letter"));
        assert!(compile(&source.replace("cluster", "letter"))
            .errors
            .is_empty());
        assert!(!completions("@lyrics { ", "").contains(&"cluster"));
        assert!(!completions("@lyrics { letter { scale: ", "")
            .iter()
            .any(|i| i.starts_with("cluster.") || *i == "letter.count"));
    }

    #[test]
    fn portable_appearance() {
        let theme = compile(
            r#"@lyrics {
            line:active { text-shadow:0 1px 2px white; }
            credits {background:#abc;fit-content:true;}
            line { shadow-duration:0.2s; browsing-scale-duration:300ms; focus { before { scale-step:duration 0.25 0.4s; } } text-wrap: balance; optical-sizing: auto; word-spacing: 0.06em; }
            line:hover {plate-scale: 0.9; plate-duration: 300ms; plate-lyrics-only:true;}
            stage {font-size:3rem; decoration-entry:false;}
            pip {font-size: 5cqw; blur:0 1px 2px;}
            backing { active-color: white; inactive-color: #333; opacity:0.8; }
            panel {decoration-flow:true;}
            singer(v2) {icon-origin:2; icon-margin-right:68px;}
            instrumental {icon:dots; dot-wave:0.3; dot-wavelength:12; dot-direction:up;
                ring {arc-color:oklch(from album-primary(#112233) .8 clamp(.07, c, .16) h);}
            }
        }"#,
        );
        assert!(theme.errors.is_empty());
        let v = &theme.rules[0].values;
        assert_eq!(v["--blyrics-credits-fit-content"], "true");
        assert_eq!(v["--blyrics-line-scale-before-step"], "duration 0.25 0.4s");
        assert_eq!(v["--blyrics-line-active-shadow"], "0 1px 2px white");
        assert_eq!(v["--blyrics-stage-font-size"], "3rem");
        assert_eq!(v["--blyrics-pip-line-blur"], "0 1px 2px");
        assert_eq!(v["--blyrics-singer-v2-icon-origin"], "2");
        assert_eq!(v["--blyrics-instrumental-dot-wave"], "0.3");
        assert!(v["--blyrics-ring-arc-color"].contains("var(--blyrics-album-primary, #112233)"));
        for bad in [
            "line { shadow-duration:-300ms; }",
            "line { focus {before {scale-step:duration -1 0s;}} }",
            "credits {fit-content:maybe;}",
            "instrumental {dot-radius:0;}",
            "instrumental {dot-wavelength:0;}",
            "line {text-wrap:auto;}",
            "line:hover {plate-scale:8;}",
            "stage {decoration-entry:never;}",
            "backing {opacity:1.7;}",
            "singer(v2) {icon-origin:5;}",
        ] {
            assert!(
                !compile(&format!("@lyrics {{ {bad} }}")).errors.is_empty(),
                "{bad}"
            );
        }
    }

    #[test]
    fn song_switch_timing_is_separate_from_line_timing() {
        let theme = compile("@lyrics { scroll { duration: 320ms; song-switch { enabled: false; duration: 940ms; easing: linear; } } }");
        assert!(theme.errors.is_empty());
        let rule = &theme.rules[0];
        assert_eq!(rule.settings["blyrics-line-scroll-duration"], "320ms");
        assert_eq!(rule.values["--blyrics-animate-song-switch"], "0");
        assert_eq!(rule.values["--blyrics-song-switch-duration"], "940ms");
        assert_eq!(rule.values["--blyrics-song-switch-easing"], "linear");
    }

    #[test]
    fn migration_values() {
        let plates=compile("@lyrics { line { stage-background: #262626; stage-radius: 0.4em; stage-border-width: 1px; stage-border-color: white; stage-corners: squircle; stage-hide-portrait: true; } instrumental { pulse-origin: bottom; pulse-glow-color: white; ring { stroke-width: 2; arc-color: red; delay: 1s; } } }");
        assert!(plates.errors.is_empty());
        let theme=compile("@lyrics { scroll { pip-target: 0.2; } line { font-size: responsive(clamp(1rem, 2vw, 4rem), <=900px 2rem, 1400px 3rem); browsing-blur: 2px; } romanization {border-radius: 6px;} credits {font-weight: 500;} }");
        assert!(theme.errors.is_empty());
        for field in [
            "line {font-size: responsive(3rem, wide 2rem);}",
            "word { active-opacity: 3; }",
            "line {focus { after {opacity-step: duration -1 0s;} }}",
            "scroll { pip-target: 2; }",
            "line { stage-corners: unknown; }",
            "line { browsing-duration: -1s; }",
            "instrumental { pulse-origin: sideways; }",
            "instrumental { ring { stroke-width: 18; } }",
        ] {
            assert!(!compile(&format!("@lyrics {{ {field} }}")).errors.is_empty());
        }
    }

    #[test]
    fn scale_timing_overrides_focus_defaults_in_either_order() {
        let defaults = "step: 1s; easing: ease-out;";
        let scale = "scale-step: duration 0.25 400ms; scale-easing: ease-in;";
        for side in ["before", "after"] {
            for (first, second) in [(scale, defaults), (defaults, scale)] {
                let theme = compile(&format!(
                    "@lyrics {{ line {{ focus {{ {side} {{ {first} {second} }} }} }} }}"
                ));
                assert!(theme.errors.is_empty());
                let values = &theme.rules[0].values;
                for (effect, step, easing) in [
                    ("scale", "duration 0.25 400ms", "ease-in"),
                    ("opacity", "1s", "ease-out"),
                    ("blur", "1s", "ease-out"),
                    ("scale-x", "1s", "ease-out"),
                ] {
                    let prefix = format!("--blyrics-line-{effect}-{side}");
                    assert_eq!(values[&format!("{prefix}-step")], step);
                    assert_eq!(values[&format!("{prefix}-easing")], easing);
                }
            }
        }
    }

    #[test]
    fn singer_styles_and_independent_timing() {
        let theme=compile("@lyrics { singer(v2) { align: right; active-color: red; } line { focus { before { filter-step: duration 0.5 400ms; step: 500ms; opacity-easing: ease-in; } } } }");
        assert!(theme.errors.is_empty());
        let values = &theme.rules[0].values;
        assert_eq!(values["--blyrics-singer-v2-active-color"], "red");
        assert_eq!(
            values["--blyrics-line-blur-before-step"],
            "duration 0.5 400ms"
        );
        assert_eq!(values["--blyrics-line-opacity-before-step"], "500ms");
        assert_eq!(values["--blyrics-line-opacity-before-easing"], "ease-in");
        assert!(!compile("@lyrics { singer(v!) { align: left; } }")
            .errors
            .is_empty());
        assert!(!compile("@lyrics { singer(v2) { align: middle; } }")
            .errors
            .is_empty());
    }
    #[test]
    fn exact_weight_stages_reach_the_stylesheet() {
        let result = compile("@lyrics { line { font-weight-stages: exact; } }");
        assert!(result.errors.is_empty());
        assert!(result.blocks[0]
            .css
            .contains("--blyrics-font-weight-stages: exact;"));
    }

    #[test]
    fn edge_decay_leaves_the_sweep_alone() {
        let highlight =
            |body: &str| compile(&format!("@lyrics {{ word {{ highlight {{ {body} }} }} }}"));
        let result = highlight("edge-trail-half-life: 0.2s;");
        assert!(result.errors.is_empty());
        let values = &result.rules[0].values;
        assert_eq!(values["--blyrics-edge-trail-half-life"], "0.2s");
        assert_eq!(values.len(), 1);
        for bad in [
            "edge-trail-half-life: 0ms;",
            "edge-trail-half-life: -2s;",
            "edge-trail-half-life: 1px;",
        ] {
            assert!(!highlight(bad).errors.is_empty());
        }
    }

    #[test]
    fn extended_colors_and_relative_channels() {
        let result = compile(
            "@lyrics {
          when hdr and fullscreen {
            @keyframes flare { 40% { active-color: color(srgb-linear 2 2 2); } }
            letter { animation: flare when(letter.duration > 300ms); }
            word {
              active-color: color(from album.primary srgb-linear calc(r * 1.2) g b);
              highlight { edge-color: color(srgb-linear 1.5 1.5 1.5); }
            }
          }
          when sdr { line { color: white; } }
        }",
        );
        assert!(
            result.errors.is_empty(),
            "{}",
            serde_json::to_string(&result.errors).unwrap()
        );
        let css = &result.blocks[0].css;
        for key in [
            "data-lyrics-hdr",
            "color(srgb-linear 2 2 2)",
            "--blyrics-word-active-color: color(from var(--blyrics-album-primary,",
            "--blyrics-edge-color: color(srgb-linear 1.5 1.5 1.5);",
        ] {
            assert!(css.contains(key), "{css}");
        }
        for invalid in [
            "when hdr and sdr { line { color: white; } }",
            "when hdr { when hdr { line { color: white; } } }",
            "letter { hdr-gain: 2; }",
            "word { highlight { edge-color: mix-color(red, blue, word.progress); } }",
            "word { highlight { edge-color: color(from red srgb-linear r g nope); } }",
        ] {
            assert!(
                !compile(&format!("@lyrics {{ {invalid} }}"))
                    .errors
                    .is_empty(),
                "{invalid}"
            );
        }
    }

    #[test]
    fn scoped_effects_keep_the_other_endpoint_from_the_nearest_parent() {
        let theme = compile(
            "@lyrics {
            when paused {
                line:active { opacity: 0.8; }
                when fullscreen {
                    line { opacity: 0.2; }
                    when synced { line:active { opacity: 0.6; } }
                }
            }
            line { opacity: 0.4; }
            when playing { line:active { opacity: 0.9; } }
        }",
        );
        assert!(theme.errors.is_empty());
        let css = &theme.blocks[0].css;
        for pair in ["0.8 0.4", "0.8 0.2", "0.6 0.2", "0.9 0.4"] {
            assert!(
                css.contains(&format!("--blyrics-line-opacity: {pair};")),
                "{css}"
            );
        }
    }

    #[test]
    fn state_selectors_use_the_host_without_adding_specificity() {
        let theme = compile(
            "@lyrics { when fullscreen and playing {
            panel { padding: 1rem; }
            line { opacity: 0.4; }
        } }",
        );
        assert!(theme.errors.is_empty());
        let css = &theme.blocks[0].css;
        assert!(css.contains(".brs-host:where([data-lyrics-playing][data-lyrics-fullscreen])"));
        assert!(css.contains(
            ":where(.brs-host[data-lyrics-playing][data-lyrics-fullscreen]) > .blyrics-container"
        ));
        assert!(!css.contains(":has("));
    }

    #[test]
    fn nested_states_match_combined_conditions() {
        let nested = compile(
            "@lyrics { when fullscreen { when paused and synced { line { scale: 1; } } } }",
        );
        let combined =
            compile("@lyrics { when synced and paused and fullscreen { line { scale: 1; } } }");
        assert!(nested.errors.is_empty() && combined.errors.is_empty());
        assert_eq!(nested.blocks[0].css, combined.blocks[0].css);
        assert!(!compile("@lyrics { when playing and paused { } }")
            .errors
            .is_empty());
        assert!(!compile("@lyrics { when none { when richsync {} } }")
            .errors
            .is_empty());
    }

    #[test]
    fn playback_settings_inherit_all_enclosing_conditions() {
        let result = compile(
            "@lyrics {
                when synced {
                    when fullscreen and playing {
                        panel { hide-credits: true; }
                        scroll { target: 0.4; above { duration: 350ms; easing: ease-out; } }
                        word { highlight { lead: 0.3; } }
                    }
                }
            }",
        );
        assert!(result.errors.is_empty());
        let css = &result.blocks[0].css;
        assert_eq!(
            css.matches("/* @lyrics-if synced playing fullscreen; ")
                .count(),
            4
        );
        assert!(css.contains("--blyrics-target-scroll-pos-ratio: 0.4;"));
        assert!(!css.contains("/* blyrics-"));
    }

    #[test]
    fn validates_reusable_ring_values_at_their_use_site() {
        let source = "$base: 4; $gap: $base; $delay: 200ms; // $gap: 80;\n.card { $gap: 40; } @lyrics { instrumental { ring { gap: $gap; delay: $delay; } } }";
        let result = compile(source);
        assert!(result.errors.is_empty());
        assert_eq!(result.rules[0].values["--blyrics-ring-gap"], "4");
        assert_eq!(result.rules[0].values["--blyrics-ring-delay"], "200ms");
        for bad in ["99", "bad", "$missing", "4px"] {
            let invalid = compile(&source.replace("4;", &format!("{bad};")));
            assert!(!invalid.errors.is_empty(), "{bad}");
        }
    }

    #[test]
    fn empty_message_uses_explicit_time() {
        let source = "@lyrics { @keyframes show { from { opacity: 0; } to { opacity: 1; } } empty { animation: show 1s; } }";
        let result = compile(source);
        assert!(result.errors.is_empty());
        assert!(result.blocks[0]
            .css
            .contains("--blyrics-empty-animation: bl-0-show 1s;"));
        assert!(!compile(&source.replace("show 1s", "show"))
            .errors
            .is_empty());
    }

    #[test]
    fn scoped_animation_names_are_distinct() {
        let result = compile(
            "@lyrics {
          @keyframes pop { 50% { scale: 1.2; } } word { animation: pop; }
          when paused { @keyframes pop { 50% { scale: 1.1; } } word { animation: pop; } }
        }",
        );
        assert!(result.errors.is_empty());
        let css = &result.blocks[0].css;
        assert!(css.contains("--blyrics-word-animation: bl-0-pop;"));
        assert!(css.contains("--blyrics-word-animation: bl-1-pop;"));
    }

    #[test]
    fn conditional_bindings_can_inherit_and_disable_clips() {
        let result = compile(
            "@lyrics {
          @keyframes pop { 50% { scale: 1.12; } }
          when richsync { word { animation: pop; } }
          when paused { word { animation: none; } }
        }",
        );
        assert!(result.errors.is_empty());
        let css = &result.blocks[0].css;
        assert!(css.contains("--blyrics-word-animation: bl-0-pop;"));
        assert!(css.contains("--blyrics-word-animation: initial;"));
    }

    #[test]
    fn letter_timeline_and_clip_conditions_use_scoped_inputs() {
        let result = compile("@lyrics {
            @keyframes pop { 50% { scale: 1.1; } }
            letter {
                animation: pop when(max(letter.syllable-index, 1) < syllable.letters), pop when(syllable.duration >= 900);
                animation-timeline: (highlight.elapsed + 50) / max(highlight.duration, 1);
                translate-x: 0.1em * letter.position * letter.highlight;
                translate-y: -1px * expression.pitch * highlight.progress;
            }
        }");
        assert!(result.errors.is_empty());
        let css = &result.blocks[0].css;
        assert_eq!(css.matches("formula(animation-timeline number").count(), 2);
        assert!(
            css.contains("formula(when number letter.syllable-index 1 max syllable.letters lt)")
        );
        assert!(css.contains("formula(when number syllable.duration 900 ge)"));
        assert!(completions(
            "@lyrics { letter { animation-timeline: highlight.",
            "highlight."
        )
        .contains(&"highlight.start"));
        assert!(completions(
            "@lyrics { letter { animation: pop when(syllable.",
            "syllable."
        )
        .contains(&"syllable.duration"));
        for invalid in [
            "word { animation: pop when(letter.index > 0); }",
            "letter { animation: pop when(syllable.duration > 10px); }",
            "letter { animation: pop when(); }",
            "letter { animation: pop; animation-timeline: 10px; }",
            "letter { animation: pop 1s; animation-timeline: highlight.progress; }",
            "line { animation: pop; animation-timeline: syllable.elapsed; }",
        ] {
            let result = compile(&format!(
                "@lyrics {{ @keyframes pop {{ 50% {{ scale: 1.1; }} }} {invalid} }}"
            ));
            assert!(!result.errors.is_empty(), "{invalid}");
        }
    }

    #[test]
    fn frame_inputs_glow_radius_and_palette_are_typed() {
        let result = compile(
            "@lyrics {
            line { color: album.primary; focus { blur: abs(scroll.velocity) * 0.01px; } }
            word { glow-radius: min(20px, word.duration * 0.012px); }
            letter { translate-y: sin(time * 4 + letter.index * 0.4) * 3px;
                scale: 1 + playback.rate / max(1, viewport.width); }
        }",
        );
        assert!(result.errors.is_empty());
        let css = &result.blocks[0].css;
        assert!(css.contains("var(--blyrics-album-primary,"));
        assert!(css.contains("formula(glow-radius px"));
        assert!(css.contains("time 4 mul letter.index"));
        assert!(!compile("@lyrics { word { glow-radius: word.progress; } }")
            .errors
            .is_empty());
        assert!(!compile("@lyrics { word { scale: album.primary; } }")
            .errors
            .is_empty());
    }

    #[test]
    fn background_beats() {
        let result = compile("@lyrics { background { audio-reactive: true; beat-threshold: 0.75; show-on-browse-pages: true; artwork { beat-speed: 3; beat-zoom: 2; } video { audio-reactive: false; beat-speed: 5; beat-zoom: 4; zoom-attack: 0.5; zoom-release: 0.12; } } }");
        assert!(result.errors.is_empty());
        let settings = &result.rules[0].settings;
        assert_eq!(settings["blyrics-shader-audioResponsive"], "true");
        assert_eq!(settings["blyrics-shader-videoAudioResponsive"], "false");
        assert_eq!(settings["blyrics-shader-audioSpeedMultiplier"], "3");
        assert_eq!(settings["blyrics-shader-videoBeatSpeedMultiplier"], "5");
        assert!(
            !compile("@lyrics { background { video { zoom-release: 0; } } }")
                .errors
                .is_empty()
        );
    }

    #[test]
    fn independent_video_settings() {
        let result = compile("@lyrics { background { framerate: 60; auto-dim: false; video { enabled: true; brightness-sample-size: 16; brightness-interval: 0ms; framerate: 144; color-smoothing: 0ms; brightness-transition: 0ms; blur-passes: 8; saturation: 1.5; warp-intensity: 1; } artwork { transition: 0.5s; } } media { video { framerate: native; color-smoothing: 75ms; color-stability: 15%; scene-cut: false; } } }");
        assert!(result.errors.is_empty());
        let settings = &result.rules[0].settings;
        assert_eq!(settings["blyrics-shader-backgroundFrameRate"], "60");
        assert_eq!(settings["blyrics-shader-videoFrameRate"], "144");
        assert_eq!(settings["blyrics-shader-videoBrightnessInterval"], "0");
        assert_eq!(settings["blyrics-shader-videoBrightnessSampleSize"], "16");
        assert_eq!(settings["blyrics-shader-videoEnabled"], "true");
        assert_eq!(settings["blyrics-shader-mediaFrameRate"], "0");
        assert_eq!(settings["blyrics-shader-mediaColorResponse"], "75");
        assert_eq!(settings["blyrics-shader-mediaColorStability"], "15");
        assert_eq!(settings["blyrics-shader-mediaSceneCut"], "false");
        for invalid in [
            "color-stability: 101%",
            "color-stability: -5%",
            "color-stability: 1",
            "scene-cut: 1",
        ] {
            assert!(
                !compile(&format!("@lyrics {{ media {{ video {{ {invalid}; }} }} }}"))
                    .errors
                    .is_empty()
            );
        }
        assert_eq!(settings["blyrics-shader-kawarpTransitionDuration"], "500");
        assert_eq!(settings["blyrics-shader-autoDimBrightArtwork"], "false");
        for invalid in [
            "framerate: -1",
            "brightness-sample-size: 65",
            "brightness-interval: -1ms",
            "enabled: yes",
            "blur-passes: 1.25",
            "color-smoothing: -1s",
            "sample-width: 0",
            "framerate: yes",
        ] {
            assert!(!compile(&format!(
                "@lyrics {{ background {{ video {{ {invalid}; }} }} }}"
            ))
            .errors
            .is_empty());
        }
    }

    #[test]
    fn relative_video_colors_and_fixed_dimming() {
        let result = compile(
            r#"@lyrics {
            background { brightness: 65%; video { brightness: 0; } artwork { brightness: 1; } }
            line { color: oklab(from video.dominant l a b); }
            line:active { color: oklch(from video.primary .9 clamp(.07, c, .16) h); }
            word {
                active-color: color(from video.primary srgb-linear calc(r * 1.5) g b);
                highlight { edge-color: color(from video.secondary srgb r g b / 50%); }
                glow { opacity: video.brightness; color: oklch(from video.secondary l c h); }
            }
        }"#,
        );
        assert!(result.errors.is_empty());
        let rule = &result.rules[0];
        assert_eq!(rule.settings["blyrics-shader-backgroundBrightness"], "0.65");
        assert_eq!(rule.settings["blyrics-shader-videoBrightness"], "0");
        assert_eq!(rule.settings["blyrics-shader-kawarpBrightness"], "1");
        assert!(rule.values["--blyrics-word-active-color"].contains(
            "from var(--blyrics-video-primary, var(--blyrics-album-primary, white)) srgb-linear"
        ));
        assert!(rule.values["--blyrics-edge-color"].ends_with("srgb r g b / 50%)"));
        assert!(rule.values["--blyrics-glow-color"].contains("from var(--blyrics-video-secondary,"));
        for invalid in [
            "panel { background: oklab(from video.primary l a b); }",
            "line { color: color(from video.primary srgb l g b); }",
            "line { color: color(from video.primary srgb calc(r / 0) g b); }",
            "line { color: oklch(from video.brightness l c h); }",
            "background { brightness: 101%; }",
        ] {
            assert!(
                !compile(&format!("@lyrics {{ {invalid} }}"))
                    .errors
                    .is_empty(),
                "{invalid}"
            );
        }
    }

    #[test]
    fn video_values_are_limited_to_paint_slots() {
        let r = compile("@lyrics { line:active { color: video.primary; } word { glow { color: video.secondary; opacity: video.brightness; } } }");
        assert!(r.errors.is_empty());
        let css = &r.blocks[0].css;
        assert!(css.contains("var(--blyrics-video-primary, var(--blyrics-album-primary, white))"));
        assert!(
            css.contains("--blyrics-highlight-glow-opacity: var(--blyrics-video-brightness, 1)")
        );
        let formula = compile("@lyrics { word { glow { color: video.primary; opacity: calc(syllable.duration / 2000); } } }");
        assert!(formula.errors.is_empty());
        let css = &formula.blocks[0].css;
        assert!(css.contains("--blyrics-glow-color: var(--blyrics-video-primary,"));
        assert!(css.contains("--blyrics-highlight-glow-opacity: formula("));
        assert!(completions("@lyrics { word { glow { opacity: ", "").contains(&"video.brightness"));
        assert!(completions("@lyrics { line:active { color: ", "").contains(&"video.primary"));
        for source in [
            "line { font-size: video.brightness; }",
            "line { color: video.unknown; }",
            "panel { background: video.secondary; }",
        ] {
            assert!(!compile(&format!("@lyrics {{ {source} }}"))
                .errors
                .is_empty());
        }
    }

    #[test]
    fn album_palette_is_available_for_long_glow_and_empty_panel_colors() {
        let result = compile(
            "@lyrics {
                panel { message-color: album.primary; icon-color: album.primary; }
                word { glow { long-color: album.primary; } }
            }",
        );
        assert!(result.errors.is_empty());
        assert_eq!(
            result.blocks[0]
                .css
                .matches("var(--blyrics-album-primary,")
                .count(),
            3
        );
        for prefix in [
            "@lyrics { panel { message-color: ",
            "@lyrics { panel { icon-color: ",
            "@lyrics { word { glow { long-color: ",
        ] {
            assert!(
                completions(prefix, "").contains(&"album.primary"),
                "{prefix}"
            );
        }
    }

    #[test]
    fn incomplete_syntax_keeps_completion_context() {
        assert!(
            completions("@lyrics { when playing { word { pulse { sco", "sco").contains(&"scope")
        );
        assert!(
            completions("@lyrics { word { pulse { attack: let", "let").contains(&"letter.duration")
        );
        assert!(
            completions("@lyrics { @keyframes gain { to { width: com", "com").contains(&"combine")
        );
        assert!(completions("@lyrics { when richsync and pl", "pl").contains(&"playing"));
        assert!(completions("@lyrics { /* paused", "paused").is_empty());
    }

    #[test]
    fn declaration_boundaries_ignore_strings_and_functions() {
        assert!(compile(r#"@lyrics { line:active { color: red; } credits { label: "Lyrics: "; } panel { background: url(https://example.invalid/test); } }"#).errors.is_empty());
        assert_eq!(
            compile("@lyrics { line { color: red font-size: 2rem; } }")
                .errors
                .len(),
            1
        );
    }

    #[test]
    fn mixed_inputs_validate_scope_units_and_constant_divisors() {
        assert!(completions(
            "@lyrics { syllable { scale: sin(word.progress * pi) * line.",
            "line."
        )
        .contains(&"line.progress"));
        assert!(
            !completions("@lyrics { line { focus { blur: 2px * ", "").contains(&"word.progress")
        );
        for source in [
            "word { scale: word.progress + syllable.progress; }",
            "line { focus { opacity: line.distance + word.progress; } }",
            "letter { translate-x: 2px * word.progress + 1em * letter.progress; }",
            "word { scale: word.progress * line.progress / (2 - 2); }",
        ] {
            assert!(
                !compile(&format!("@lyrics {{ {source} }}"))
                    .errors
                    .is_empty(),
                "{source}"
            );
        }
    }

    #[test]
    fn preserve_css_calculations() {
        let result = compile("@lyrics { line { gap: calc(1em + 2px); } backing { inactive-color: color(display-p3 1 1 1 / 0.3); } line:hover { active-text-shadow: 0 0 14px rgb(255 255 255 / 0.75); } }");
        assert!(result.errors.is_empty());
        assert_eq!(
            result.rules[0].values["--blyrics-padding"],
            "calc(1em + 2px)"
        );
    }

    #[test]
    fn accept_zero_in_dynamic_length_tracks() {
        for property in [
            "translate-x",
            "translate-y",
            "letter-spacing",
            "glow-radius",
        ] {
            let result = compile(&format!("@lyrics {{ @keyframes move {{ from {{ {property}: 0; }} to {{ {property}: 2px * expression.intensity; }} }} letter {{ animation: move; }} }}"));
            assert!(result.errors.is_empty(), "{property}");
            let frames = result.rules[0].keyframes.values().next().unwrap();
            assert_eq!(
                frames[0].values[property],
                format!("formula({property} px 0)")
            );
        }
    }

    #[test]
    fn constant_arithmetic_in_keyframes() {
        let result = compile("@lyrics { @keyframes grow { to { width: combine(0.05 + 0.05); scale: max(1, 1.2); } } letter { animation: grow; } }");
        assert!(result.errors.is_empty());
        let frames = result.rules[0].keyframes.values().next().unwrap();
        assert_eq!(
            frames[0].values["width"],
            "formula(+width number 0.05 0.05 add)"
        );
        assert!(frames[0].values["scale"].ends_with("max)"));
    }

    #[test]
    fn formula_transitions_preserve_function_easings() {
        for easing in [
            "cubic-bezier(0.22, 1, 0.36, 1)",
            "steps(4, end)",
            "linear(0, 0.25 50%, 1)",
        ] {
            let result = compile(&format!(
                "@lyrics {{ line {{ transition: calc(line.duration / 4) {easing}; }} }}"
            ));
            assert!(result.errors.is_empty());
            let values = &result.rules[0].values;
            assert_eq!(
                values["--blyrics-scale-transition-duration"],
                "formula(value number line.duration 4 div)"
            );
            assert_eq!(values["--blyrics-line-enter-easing"], easing);
            assert_eq!(values["--blyrics-line-exit-easing"], easing);
        }
    }

    #[test]
    fn compile_timing_and_focus_steps_into_the_animation() {
        let result = compile(
            r#"@lyrics {
            word { pulse { attack: syllable.duration / 3; hold: 50ms; settle: 100ms; weight: 200; }
                   glow { opacity: word.progress; color: red; } }
            line { transition: calc(line.duration / 4) ease-in; focus { step: calc(line.duration / 2); opacity: 1 0.5; } }
            letter { scale: 1 + 0.05; }
        }"#,
        );
        assert!(result.errors.is_empty());
        let rule = &result.rules[0];
        let stops = &rule.keyframes[&rule.values["--blyrics-word-pulse-animation"]];
        assert_eq!(
            stops[0].values["duration"],
            "formula(value number syllable.duration 3 div)"
        );
        assert_eq!(stops[1].values["duration"], "50ms");
        assert_eq!(stops[2].values["duration"], "100ms");
        assert_eq!(rule.values["--blyrics-glow-color"], "red");
        assert_eq!(rule.values["--blyrics-line-enter-easing"], "ease-in");
        assert_eq!(
            rule.values["--blyrics-scale-transition-duration"],
            "formula(value number line.duration 4 div)"
        );
        assert!(rule
            .values
            .values()
            .any(|v| v == "formula(value number line.duration 2 div)"));
    }

    #[test]
    fn timeline_settings_and_combined_clips() {
        let result = compile(
            r#"@lyrics {
          @keyframes thicken { from { font-weight: +0; width: combine(0); }
            to { font-weight: +400; width: combine(0.125); blur: combine(2px); hue-rotate: combine(35deg); } }
          line { transition: calc(line.duration / 4); focus { font-weight: combine(120 - abs(line.distance) * 20); scale: combine(1.1); } }
          line:active { font-weight: +80; }
          letter { animation: thicken calc(syllable.duration / 2) stagger(calc(10ms * playback.rate)); opacity: combine(1 - letter.highlight * 0.3); }
          word {
            pulse { scope: letter; attack: syllable.duration / syllable.letters * 2; weight: calc(200 * playback.rate); width: 0.125; timeline: letter.highlight; }
            glow { min-duration: calc(0.3s + syllable.duration); radius-to: 12px * word.progress; }
            highlight { duration: 1 + word.progress; lead: calc(15%); }
            wobble-duration: syllable.duration;
          }
          instrumental { dot-wave: line.progress; ring { wave-duration: line.duration / 2; delay: calc(100ms); duration-scale: playback.rate; } }
          scroll { duration: 500 + abs(line.distance) * 30; }
        }"#,
        );
        assert!(result.errors.is_empty());
        let dynamic=compile("@lyrics { @keyframes grow { to { width: combine(0.12 * letter.highlight); } } letter { animation: grow; } }");
        assert!(dynamic.errors.is_empty());
        let invalid=compile("@lyrics { @keyframes grow { to { width: combine(0.12 * letter.highlight); } } line { animation: grow; } }");
        assert_eq!(invalid.errors.len(), 1);
        let v = &result.rules[0].values;
        assert_eq!(
            v["--blyrics-word-pulse-attack"],
            "formula(value number syllable.duration syllable.letters div 2 mul)"
        );
        assert!(v["--blyrics-focus-animation"].contains("formula(+font-weight"));
        assert!(v["--blyrics-line-animation"].contains("formula(+font-weight"));
        assert!(v["--blyrics-highlight-glow-min-duration"].contains("300"));
        assert!(v["--blyrics-ring-wave-duration"].contains("line.duration"));
        for invalid in [
            "line { color: combine(red); }",
            "word { glow { easing: combine(ease); } }",
            "word { highlight { lead: letter.index; } }",
        ] {
            assert!(
                !compile(&format!("@lyrics {{ {invalid} }}"))
                    .errors
                    .is_empty(),
                "{invalid}"
            );
        }
    }

    #[test]
    fn expressions_are_bounded() {
        let deep = "(".repeat(200);
        let close = ")".repeat(200);
        let result = compile(&format!(
            "@lyrics {{ word {{ scale: {deep}word.progress{close}; }} }}"
        ));
        assert_eq!(result.errors.len(), 1);
    }
}
