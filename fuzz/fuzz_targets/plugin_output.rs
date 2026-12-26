#![no_main]
libfuzzer_sys::fuzz_target!(|data: &[u8]| karastella_fuzz::plugin_output(data));
