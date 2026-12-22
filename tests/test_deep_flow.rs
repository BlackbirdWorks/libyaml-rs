use std::ffi::CStr;
use std::mem::MaybeUninit;
use std::time::Instant;

use libyaml_rs::{
    yaml_event_delete, yaml_event_t, yaml_event_type_t, yaml_parser_delete,
    yaml_parser_initialize, yaml_parser_parse, yaml_parser_set_input_string, yaml_parser_t,
};

#[derive(Debug)]
struct ParseError {
    problem: String,
    line: u64,
    column: u64,
    context_line: u64,
    context_column: u64,
}

fn parse_all(input: &[u8]) -> Result<usize, ParseError> {
    let mut parser = MaybeUninit::<yaml_parser_t>::uninit();
    unsafe {
        assert!(
            yaml_parser_initialize(parser.as_mut_ptr()).ok,
            "yaml_parser_initialize failed"
        );
        let parser = parser.as_mut_ptr();
        yaml_parser_set_input_string(parser, input.as_ptr(), input.len() as u64);

        let mut events = 0usize;
        let result = loop {
            let mut event = MaybeUninit::<yaml_event_t>::uninit();
            if !yaml_parser_parse(parser, event.as_mut_ptr()).ok {
                let p = &*parser;
                let problem = if p.problem.is_null() {
                    String::new()
                } else {
                    CStr::from_ptr(p.problem).to_string_lossy().into_owned()
                };
                break Err(ParseError {
                    problem,
                    line: p.problem_mark.line,
                    column: p.problem_mark.column,
                    context_line: p.context_mark.line,
                    context_column: p.context_mark.column,
                });
            }
            let mut event = event.assume_init();
            let done = event.type_ == yaml_event_type_t::YAML_STREAM_END_EVENT;
            yaml_event_delete(&mut event);
            events += 1;
            if done {
                break Ok(events);
            }
        };

        yaml_parser_delete(parser);
        result
    }
}

#[test]
fn issue_123_deep_and_wide_flow_under_outer_block_key() {
    let depth = 9_999;
    let items = 500_000;
    let mut doc = String::with_capacity(3 + depth * 2 + items * 2);
    doc.push_str("f: ");
    doc.extend(std::iter::repeat('[').take(depth));
    for _ in 0..items {
        doc.push_str("0,");
    }
    doc.extend(std::iter::repeat(']').take(depth));

    let start = Instant::now();
    let count = parse_all(doc.as_bytes()).expect("deep and wide flow should parse");
    let elapsed = start.elapsed();

    // StreamStart, DocumentStart, MappingStart, Scalar("f"), depth SeqStart,
    // items Scalar("0"), depth SeqEnd, MappingEnd, DocumentEnd, StreamEnd
    assert_eq!(count, 4 + depth + items + depth + 3);
    assert!(elapsed.as_secs() < 10, "parse took too long: {elapsed:?}");
}

#[test]
fn yaml_serde_1_nested_flow_maps_and_lists() {
    let n = 10_000;
    let doc = format!("{}{}", "{\"\": [".repeat(n), "]}".repeat(n));

    let start = Instant::now();
    let count = parse_all(doc.as_bytes()).expect("nested flow maps should parse");
    let elapsed = start.elapsed();

    // StreamStart, DocumentStart, n*(MappingStart, Scalar(""), SequenceStart),
    // n*(SequenceEnd, MappingEnd), DocumentEnd, StreamEnd
    assert_eq!(count, 2 + n * 5 + 2);
    assert!(elapsed.as_secs() < 10, "parse took too long: {elapsed:?}");
}

#[test]
fn interleaved_dead_key_holes_in_flow_mappings() {
    let depth = 9_999;
    let doc = format!("{}1{}", "{a: ".repeat(depth), "}".repeat(depth));

    let count = parse_all(doc.as_bytes()).expect("nested {a: ...} should parse");
    // StreamStart, DocumentStart, depth*(MappingStart, Scalar("a")), Scalar("1"),
    // depth*MappingEnd, DocumentEnd, StreamEnd
    assert_eq!(count, 2 + depth * 3 + 1 + 2);
}

#[test]
fn stale_required_block_key_error_parity() {
    let single_line_long_key = format!("k: 1\n{}: 1", "a".repeat(1025));
    let err = parse_all(single_line_long_key.as_bytes()).expect_err("long block key must fail");
    assert_eq!(err.problem, "could not find expected ':'");
    assert_eq!((err.line, err.column), (1, 1025));
    assert_eq!((err.context_line, err.context_column), (1, 0));

    let root_long_key = format!("{}: 1", "a".repeat(1025));
    let err = parse_all(root_long_key.as_bytes()).expect_err("root long key must fail");
    assert_eq!(err.problem, "mapping values are not allowed in this context");
    assert_eq!((err.line, err.column), (0, 1025));

    let multiline_key = "k: 1\na\n: 1";
    let err = parse_all(multiline_key.as_bytes()).expect_err("multiline block key must fail");
    assert_eq!(err.problem, "could not find expected ':'");
    assert_eq!((err.line, err.column), (2, 0));
    assert_eq!((err.context_line, err.context_column), (1, 0));

    let long_flow_key = format!("{{ {} }}", "a".repeat(1025));
    parse_all(long_flow_key.as_bytes()).expect("flow simple key > 1024 bytes is not required");

    let nested_then_missing_colon = format!(
        "a: {}{}\n{}: 1",
        "[".repeat(2000),
        "]".repeat(2000),
        "b".repeat(1030)
    );
    let err = parse_all(nested_then_missing_colon.as_bytes())
        .expect_err("required block key after deep flow must still fail");
    assert_eq!(err.problem, "could not find expected ':'");
    assert_eq!((err.line, err.column), (1, 1030));
    assert_eq!((err.context_line, err.context_column), (1, 0));
}
