use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn tests_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests")
}

fn run(args: &[&Path]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_payments-engine"))
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn fixtures() {
    let mut failures = Vec::new();
    let mut checked = 0;
    for entry in fs::read_dir(tests_dir().join("fixtures")).unwrap() {
        let input = entry.unwrap().path();
        let name = input.file_name().unwrap().to_str().unwrap().to_string();
        let Some(case) = name.strip_suffix(".input.csv") else {
            continue;
        };
        let expected = fs::read(input.with_file_name(format!("{case}.expected.csv"))).unwrap();
        checked += 1;
        let output = run(&[&input]);
        if output.status.code() != Some(0) || output.stdout != expected {
            failures.push(format!(
                "{case}: exit {:?}\n--- stdout\n{}--- expected\n{}",
                output.status.code(),
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&expected),
            ));
        }
    }
    assert!(checked > 0, "no fixtures found");
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

fn assert_fatal(output: Output, stderr_contains: &str) {
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains(stderr_contains), "stderr: {stderr}");
}

#[test]
fn no_argument() {
    assert_fatal(run(&[]), "usage");
}

#[test]
fn missing_file() {
    assert_fatal(
        run(&[&tests_dir().join("fatal/does_not_exist.csv")]),
        "does_not_exist.csv",
    );
}

#[test]
fn empty_file() {
    assert_fatal(
        run(&[&tests_dir().join("fatal/empty.csv")]),
        "missing header",
    );
}

#[test]
fn wrong_header() {
    assert_fatal(
        run(&[&tests_dir().join("fatal/wrong_header.csv")]),
        "invalid header",
    );
}

#[test]
fn mixed_rows_log_to_stderr() {
    let output = run(&[&tests_dir().join("fixtures/mixed.input.csv")]);
    assert_eq!(output.status.code(), Some(0));
    assert!(!output.stderr.is_empty());
}
