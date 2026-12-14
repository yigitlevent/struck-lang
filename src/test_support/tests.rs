use super::*;

#[test]
fn accepts_a_fixture_runner_that_runs_each_item_once_and_reports_every_failure_in_order() {
    let runs: Vec<AtomicU64> = (0..50).map(|_| AtomicU64::new(0)).collect();
    let items: Vec<usize> = (0..50).collect();
    let outcome = std::panic::catch_unwind(|| {
        for_each_fixture(
            &items,
            |item| format!("item {item}"),
            |&item| {
                runs[item].fetch_add(1, Ordering::Relaxed);
                assert!(item != 31 && item != 7, "broken");
            },
        )
    });
    let message = outcome
        .expect_err("two items panic, so the runner fails")
        .downcast::<String>()
        .map(|message| *message)
        .unwrap_or_default();
    let first = message.find("item 7: broken");
    let second = message.find("item 31: broken");
    assert!(
        message.starts_with("2 of 50 failed") && first.is_some() && first < second,
        "both failures, in the items' order {message:?}"
    );
    assert!(
        runs.iter().all(|count| count.load(Ordering::Relaxed) == 1),
        "every item runs once {runs:?}"
    );
}

#[test]
fn accepts_a_fixture_runner_that_gives_each_result_in_the_items_order() {
    let items: Vec<u32> = (0..100).collect();
    let squares = for_each_fixture(&items, |item| item.to_string(), |item| item * item);
    let expected: Vec<u32> = items.iter().map(|item| item * item).collect();
    assert!(squares == expected, "results in order {squares:?}");
}
