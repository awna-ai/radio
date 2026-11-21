#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    radio_fuzz::network_code(data);
});
