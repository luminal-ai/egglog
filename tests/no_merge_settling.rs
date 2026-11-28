//! LUMINAL PATCH: a `:no-merge` function's two values for one key are a
//! conflict only if they are still two classes once the rebuild has closed
//! the union-find under congruence. A union can collapse two keys one rebuild
//! pass before the values they map to.
use egglog::EGraph;

/// `(B x a)` and `(B x b)` collapse as soon as `a = b` is in the union-find;
/// `(Sh (Cons a Nil))` and `(Sh (Cons b Nil))` one level later.
#[test]
fn a_key_that_collapses_before_its_value_is_no_conflict() {
    EGraph::default()
        .parse_and_run_program(
            None,
            r#"
          (datatype E (V String))
          (datatype L (Cons E L) (Nil))
          (datatype S (Sh L))
          (datatype T (In String) (B T E))
          (function shape (T) S :no-merge)
          (let x (In "x"))
          (set (shape (B x (V "a"))) (Sh (Cons (V "a") (Nil))))
          (set (shape (B x (V "b"))) (Sh (Cons (V "b") (Nil))))
          (union (V "a") (V "b"))
          (check (= (B x (V "a")) (B x (V "b"))))
          (check (= (shape (B x (V "a"))) (Sh (Cons (V "b") (Nil)))))
        "#,
        )
        .expect("congruent keys whose values become one class are no conflict");
}

/// Settling only waits for the rebuild: values that stay two classes are
/// still a conflict.
#[test]
fn values_that_stay_two_classes_still_conflict() {
    let error = EGraph::default()
        .parse_and_run_program(
            None,
            r#"
          (datatype E (V String))
          (datatype L (Cons E L) (Nil))
          (datatype S (Sh L))
          (datatype T (In String) (B T E))
          (function shape (T) S :no-merge)
          (let x (In "x"))
          (set (shape (B x (V "a"))) (Sh (Cons (V "two") (Nil))))
          (set (shape (B x (V "b"))) (Sh (Cons (V "three") (Nil))))
          (union (V "a") (V "b"))
        "#,
        )
        .expect_err("two shapes that never become one class conflict");
    assert!(
        error.to_string().contains("Illegal merge attempted for function shape"),
        "{error}"
    );
}
