#![no_main]
libfuzzer_sys::fuzz_target!(|data: &[u8]| karastella_fuzz::skin_toml(data));
