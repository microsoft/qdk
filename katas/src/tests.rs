// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use qsc::interpret::{Error, output::CursorReceiver};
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

fn run_check_solution(solution: &str, verification: &str) -> Result<bool, Vec<Error>> {
    let mut cursor = Cursor::new(Vec::new());
    let mut receiver = CursorReceiver::new(&mut cursor);
    let result = crate::check_solution(
        vec![
            ("solution".into(), solution.into()),
            ("verification".into(), verification.into()),
        ],
        &mut receiver,
    );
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
    let result =
        run_check_solution(&solution, &verification).expect("exercise should run successfully");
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

fn test_oracle_kata(solution_source: impl AsRef<Path>, exercise: &str, expected_result: bool) {
    let content_dir = Path::new("content");
    let exercise_dir = content_dir.join(exercise);
    let mut sources = vec![
        solution_source.as_ref().to_path_buf(),
        exercise_dir.join("Verification.qs"),
        content_dir.join("KatasLibrary.qs"),
    ];
    let common = exercise_dir.with_file_name("Common.qs");
    if common.exists() {
        sources.push(common);
    }
    test_check_sources(&sources, expected_result);
}

fn test_check_sources(sources: &[PathBuf], expected_result: bool) {
    let sources = sources
        .iter()
        .map(|path| {
            let contents = fs::read_to_string(path).expect("source file should be readable");
            (path.display().to_string().into(), contents.into())
        })
        .collect();

    let mut cursor = Cursor::new(Vec::new());
    let mut receiver = CursorReceiver::new(&mut cursor);
    let result = crate::check_solution(sources, &mut receiver);
    println!("{}", receiver.dump());
    assert_eq!(
        result.expect("exercise should run successfully"),
        expected_result,
        "exercise result is different than expected"
    );
}

#[test]
fn test_marking_oracle_accepts_reference_solution() {
    let solution_source = Path::new("content/solving_sat/and/Solution.qs");
    test_oracle_kata(solution_source, "solving_sat/and", true);
}

#[test]
fn test_marking_oracle_rejects_measurement() {
    let solution_source = test_cases_dir().join("oracle_and").join("Measurement.qs");
    test_oracle_kata(solution_source, "solving_sat/and", false);
}

#[test]
fn test_marking_oracle_rejects_relative_phase() {
    let solution_source = test_cases_dir().join("oracle_and").join("RelativePhase.qs");
    test_oracle_kata(solution_source, "solving_sat/and", false);
}

#[test]
fn test_marking_oracle_rejects_occasional_measurement() {
    let test_cases_dir = test_cases_dir().join("oracle_and");
    let sources = [
        test_cases_dir.join("OccasionalMeasurement.qs"),
        test_cases_dir.join("RepeatedVerification.qs"),
        Path::new("content").join("KatasLibrary.qs"),
    ];
    test_check_sources(&sources, false);
}

#[test]
fn test_coloring_oracle_accepts_reference_solution() {
    let solution_source = Path::new("content/solving_graph_coloring/vertex_coloring/Solution.qs");
    test_oracle_kata(
        solution_source,
        "solving_graph_coloring/vertex_coloring",
        true,
    );
}

#[test]
fn test_coloring_oracle_rejects_reset() {
    let solution_source = test_cases_dir().join("vertex_coloring").join("Reset.qs");
    test_oracle_kata(
        solution_source,
        "solving_graph_coloring/vertex_coloring",
        false,
    );
}

#[test]
fn test_coloring_oracle_rejects_changed_first_color() {
    let solution_source = test_cases_dir()
        .join("vertex_coloring")
        .join("ChangedFirstColor.qs");
    test_oracle_kata(
        solution_source,
        "solving_graph_coloring/vertex_coloring",
        false,
    );
}
