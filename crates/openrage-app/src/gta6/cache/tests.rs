use std::cell::Cell;

use super::*;

#[test]
fn an_empty_read_is_tried_again_and_a_full_one_is_kept() {
    static CACHE: PerGame<Vec<u32>> = PerGame::new();
    let reads = Cell::new(0);
    let read = |value: Vec<u32>| {
        let reads = &reads;
        move || {
            reads.set(reads.get() + 1);
            value
        }
    };
    let game = Path::new("/game/one");
    assert!(CACHE.get(game, read(vec![]), |v| !v.is_empty()).is_empty());
    assert_eq!(*CACHE.get(game, read(vec![7]), |v| !v.is_empty()), [7]);
    assert_eq!(*CACHE.get(game, read(vec![8]), |v| !v.is_empty()), [7]);
    assert_eq!(reads.get(), 2);
    // Another game is read for itself.
    assert_eq!(*CACHE.get(Path::new("/game/two"), read(vec![9]), |v| !v.is_empty()), [9]);
}
