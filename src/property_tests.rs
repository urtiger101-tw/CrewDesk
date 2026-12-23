use proptest::test_runner::{Config, RngSeed};

pub(crate) fn config() -> Config {
    Config {
        rng_seed: RngSeed::Fixed(0x4352_4557_4445_534b),
        // Regression examples belong in the tests, even when running locally.
        failure_persistence: None,
        ..Config::default()
    }
}
