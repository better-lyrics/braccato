use lyrics_theme::compile;
use lyrics_values::{
    formula::{inputs, Code},
    gradient, length, parse_list, parse_text_shadows, read_color, time,
};

#[test]
fn emitted_programs_use_the_renderers_operands() {
    for input in inputs("letter") {
        let source=format!("@lyrics {{ letter {{ animation: glow; animation-timeline: calc({input} / 2 + 0.25); }} @keyframes glow {{ to {{ opacity: 0.6; }} }} }}");
        let out = compile(&source);
        assert!(out.errors.is_empty(), "{input}");
        let clip = &out.rules[0].values["--blyrics-letter-animation"];
        let program = &clip[clip.find("formula(").unwrap()..];
        assert!(Code::parse(program).is_some(), "{program}");
    }
}

#[test]
fn host_calculations_and_lyric_formulas_share_precedence() {
    let expr = "calc(1e2 + -3 * (2 + 4))";
    assert_eq!(time(expr), Some(82.));
    assert_eq!(length(expr, Some(12.), 16., Some((800., 600.))), Some(82.));
    let output = compile(&format!("@lyrics {{ word {{ opacity: {expr}; }} }}"));
    assert!(output.errors.is_empty());
    assert!(output.rules[0]
        .values
        .values()
        .any(|v| v.contains("100 3 neg 2 4 add mul add")));
    assert_eq!(
        lyrics_values::time("125ms").map(lyrics_values::seconds),
        Some(0.125)
    );
    assert_eq!(time("calc(1s - 125ms)"), Some(875.));
    assert_eq!(
        length("calc(2em + 5px)", Some(12.), 16., Some((800., 600.))),
        Some(29.)
    );
    assert_eq!(parse_list("1 2rem 3px", 16.), [1., 32., 3.]);
}

#[test]
fn nested_colors_are_shared_by_tracks_shadows_and_gradients() {
    let color = "color-mix(in srgb, orange 50%, rgb(0, 0, 255))";
    let out=compile(&format!("@lyrics {{ @keyframes tint {{ to {{ color: {color}; text-shadow: 1px 2px 3px {color}; }} }} letter {{ animation: tint; }} }}"));
    assert!(out.errors.is_empty());
    let shadow = parse_text_shadows(&format!("1px 2px 3px {color}"), 12., 16., "black");
    let gradient =
        gradient::parse(&format!("linear-gradient(to bottom, {color}, transparent)")).unwrap();
    assert_eq!(read_color(&shadow[0].color), Some(gradient.stops[0].1));
    assert!(read_color("orange").is_some());
}

#[test]
fn lengths_use_the_same_root_and_defer_letter_size() {
    use lyrics_values::Motion;
    for (text, px) in [("1.5rem", 30.), ("2em", 24.), ("3px", 3.)] {
        assert_eq!(length(text, Some(12.), 20., Some((800., 600.))), Some(px));
        let shadow = parse_text_shadows(&format!("{text} 0"), 12., 20., "red");
        assert_eq!(shadow[0].x, px);
        let motion = Motion::parse(&format!("translateX({text})"), 20.);
        assert_eq!(motion.offset_px(12.), (px, 0.));
        let result = compile(&format!(
            "@lyrics {{ @keyframes lift {{ to {{ translate-x: {text}; }} }} }}"
        ));
        assert!(result.errors.is_empty(), "{text}");
    }
    assert_eq!(parse_list("1.5rem, 2px 2em", 20.), [30., 2.]);
    assert_eq!(length("2em", None, 20., None), None);
    assert_eq!(length("bad", Some(12.), 20., None), None);
}

#[test]
fn timing_slots_accept_bare_values_and_explicit_units() {
    for t in ["125", "125ms", "0.125s"] {
        let source = format!(
            r#"@lyrics {{
            panel {{ line-synced-animation-delay: {t}; passive-scroll-line-duration: {t}; }}
            scroll {{ early: {t}; duration: {t}; }}
            line {{ transition: {t} ease; focus {{ step: lines {t}; }} }}
            word {{ pulse {{ attack: {t}; hold: {t}; settle: {t}; }}
                   glow {{ min-duration: {t}; long-threshold: {t}; }} }}
            @keyframes lift {{ to {{ scale: 1.2; }} }}
            letter {{ animation: lift {t} {t} stagger({t}) 2; handoff: {t}; }}
        }}"#
        );
        let result = compile(&source);
        assert!(result.errors.is_empty(), "{t}");
        assert_eq!(time(t), Some(125.));
    }
    assert_eq!(time("125px"), None);
    assert_eq!(time("1s / 0"), None);
}

#[test]
fn percentages_and_nested_separators_have_one_meaning() {
    use lyrics_values::{fraction, offset, parts, ratio};
    assert_eq!(ratio("125%"), Some(1.25));
    assert_eq!(fraction("125%"), Some(1.));
    assert_eq!(offset("25%"), fraction("0.25"));
    assert_eq!(ratio("1px"), None);
    assert_eq!(
        parts("a, calc(1 + max(2, 3)), b", ',').collect::<Vec<_>>(),
        ["a", "calc(1 + max(2, 3))", "b"]
    );
    assert_eq!(
        parts(" a\t calc(2 + 3) ", ' ').collect::<Vec<_>>(),
        ["a", "calc(2 + 3)"]
    );
}

#[test]
fn host_css_uses_css_bounds_and_resolves_tokens_after_compilation() {
    let px = |v| length(v, None, 16., Some((1000., 600.)));
    assert_eq!(px("clamp(3rem, 4vw, 30px)"), Some(48.));
    assert_eq!(px("max(1rem, 2vw, 40px)"), Some(40.));
    assert_eq!(px("min(3rem, 4vw, 30px)"), Some(30.));
    let source = "@lyrics {
        line { fade-in: var(--fade, 300ms); fade-out: $fade; focus { step: lines $b; before { filter-step: var(--s, 200ms); } } }
        line:hover { duration: $fade; }
        word { rise-extra-duration: $fade; wobble-duration: $fade; active-color: color-mix(in srgb, $accent 50%, red); }
        instrumental { fade-duration: $fade; oscillation-duration: $fade; pulse-duration: $fade; }
        credits { fade-duration: $fade; }
    }";
    assert!(
        compile(source).errors.is_empty(),
        "{}",
        serde_json::json!(compile(source).errors)
    );
}

#[test]
fn diagnostics_keep_host_css_and_authored_tokens_intact() {
    let source = r#"@lyrics {
        panel { background: #111 url("cover.jpg") center / cover no-repeat; }
        line { transition: 200ms cubic-bezier($x1, 0, 0.2, 1); }
    }"#;
    assert!(compile(source).errors.is_empty());
    for (field, token) in [
        ("fade-in: 50%", "%"),
        ("fade-in: 2h", "h"),
        ("focus { blur: 2em; }", "em"),
        ("focus { blur: $bd; }", "$bd"),
        ("fade-in: $typo", "$typo"),
    ] {
        let text = format!("$bd: 5em; $typo: 200px; @lyrics {{ line {{ {field}; }} }}");
        let errors = serde_json::json!(compile(&text).errors);
        let issue = &errors[0];
        assert_eq!(
            issue["from"],
            text.rfind(token).unwrap(),
            "{field} {errors}"
        );
        assert_eq!(issue["to"], text.rfind(token).unwrap() + token.len());
        assert!(issue["replacement"].is_null());
    }
}
