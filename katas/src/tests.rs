// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use qsc::{
    SourceContents, SourceName,
    interpret::{Error, output::CursorReceiver},
};
use std::{
    env, fs,
    io::Cursor,
    path::{Path, PathBuf},
};

fn test_cases_dir() -> PathBuf {
    env::current_dir()
        .expect("test should have current directory")
        .join("test_cases")
}

fn content_dir() -> PathBuf {
    env::current_dir()
        .expect("test should have current directory")
        .join("content")
}

fn run_check_solution(sources: Vec<(SourceName, SourceContents)>) -> Result<bool, Vec<Error>> {
    let mut cursor = Cursor::new(Vec::new());
    let mut receiver = CursorReceiver::new(&mut cursor);
    let result = crate::check_solution(sources, &mut receiver);
    println!("{}", receiver.dump());
    result
}

fn test_check_solution(
    solution_source: impl AsRef<Path>,
    verification_source: impl AsRef<Path>,
    expected_result: bool,
) {
    let solution = fs::read_to_string(solution_source).expect("solution file should be readable");
    let verification =
        fs::read_to_string(verification_source).expect("verification file should be readable");
    let library = fs::read_to_string(content_dir().join("KatasLibrary.qs"))
        .expect("library file should be readable");
    let result = run_check_solution(vec![
        ("solution".into(), solution.into()),
        ("verification".into(), verification.into()),
        ("library".into(), library.into()),
    ])
    .expect("exercise should run successfully");
    assert!(
        result == expected_result,
        "exercise result is different than expected"
    );
}

#[test]
fn test_check_solution_is_correct() {
    let solution_source = test_cases_dir().join("apply_x").join("Correct.qs");
    let verification_source = test_cases_dir().join("apply_x").join("Verification.qs");
    test_check_solution(solution_source, verification_source, true);
}

#[test]
fn test_check_solution_is_incorrect() {
    let solution_source = test_cases_dir().join("apply_x").join("Incorrect.qs");
    let verification_source = test_cases_dir().join("apply_x").join("Verification.qs");
    test_check_solution(solution_source, verification_source, false);
}

fn zero_plus_inc_dir() -> PathBuf {
    content_dir()
        .join("distinguishing_states")
        .join("zero_plus_inc")
}

#[test]
fn test_zero_plus_inc_accepts_reference_solution() {
    let solution_source = zero_plus_inc_dir().join("Solution.qs");
    let verification_source = zero_plus_inc_dir().join("Verification.qs");
    test_check_solution(solution_source, verification_source, true);
}

#[test]
fn test_zero_plus_inc_rejects_wrong_outcome() {
    let solution_source = test_cases_dir()
        .join("zero_plus_inc")
        .join("WrongOutcome.qs");
    let verification_source = zero_plus_inc_dir().join("Verification.qs");
    test_check_solution(solution_source, verification_source, false);
}

#[test]
fn test_zero_plus_inc_rejects_wrong_basis() {
    let solution_source = test_cases_dir().join("zero_plus_inc").join("WrongBasis.qs");
    let verification_source = zero_plus_inc_dir().join("Verification.qs");
    test_check_solution(solution_source, verification_source, false);
}
