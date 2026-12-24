//! Golden-output tests: run the example programs in `examples/` and compare
//! against the output produced by CPython (stored next to each program).

use pyrs::run_capture;

const CASES: &[(&str, &str, &str)] = &[
    (
        "fizzbuzz",
        include_str!("../examples/fizzbuzz.py"),
        include_str!("../examples/fizzbuzz.out"),
    ),
    (
        "sorting",
        include_str!("../examples/sorting.py"),
        include_str!("../examples/sorting.out"),
    ),
    (
        "linked_list",
        include_str!("../examples/linked_list.py"),
        include_str!("../examples/linked_list.out"),
    ),
    (
        "wordcount",
        include_str!("../examples/wordcount.py"),
        include_str!("../examples/wordcount.out"),
    ),
    (
        "life",
        include_str!("../examples/life.py"),
        include_str!("../examples/life.out"),
    ),
    (
        "bank",
        include_str!("../examples/bank.py"),
        include_str!("../examples/bank.out"),
    ),
    (
        "expr_eval",
        include_str!("../examples/expr_eval.py"),
        include_str!("../examples/expr_eval.out"),
    ),
    (
        "soak",
        include_str!("../examples/soak.py"),
        include_str!("../examples/soak.out"),
    ),
    (
        "oop",
        include_str!("../examples/oop.py"),
        include_str!("../examples/oop.out"),
    ),
];

#[test]
fn examples_match_cpython_golden_output() {
    for (name, src, expected) in CASES {
        let (_, out) =
            run_capture(src).unwrap_or_else(|e| panic!("{name} failed: {}", e.display()));
        assert_eq!(out, *expected, "example '{name}' output mismatch");
    }
}
