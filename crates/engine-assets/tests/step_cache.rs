//! The STEP model cache's counter (decision 0793): the second load of an unchanged file reads
//! the cache only. One test in its own binary, so no other test reads STEP files meanwhile.

use engine_assets::step_cache;
use std::path::Path;

#[test]
fn a_second_load_reads_no_step_file() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../engine-step/tests/fixtures");
    let tmp = engine_host::temp_dir("step-cache-count").unwrap();
    let cache = tmp.path().join("cache");
    let file = fixtures.join("small.step");
    let before = step_cache::reads();
    let first = step_cache::load_in(&file, Some(&cache), true).unwrap();
    assert_eq!(step_cache::reads(), before + 1, "the first load reads the file");
    let second = step_cache::load_in(&file, Some(&cache), true).unwrap();
    assert_eq!(step_cache::reads(), before + 1, "the second reads the cache only");
    assert_eq!(step_cache::to_bytes(&first), step_cache::to_bytes(&second));
}
