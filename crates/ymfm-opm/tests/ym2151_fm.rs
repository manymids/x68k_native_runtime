//! The numbers of `golden` are from the C++ ymfm.

use ymfm_opm::{Ym2151, YmfmOutput2};

#[allow(dead_code)]
mod golden {
    include!("golden/ym2151_fm.rs");
}

fn write_reg_ym2151(chip: &mut Ym2151, addr: u8, data: u8) {
    chip.write_address(addr);
    chip.write_data(data);
}

fn generate_2_opm(chip: &mut Ym2151, count: usize) -> Vec<[i32; 2]> {
    let mut output = vec![YmfmOutput2 { data: [0; 2] }; count];
    chip.generate(&mut output);
    output.iter().map(|s| s.data).collect()
}

fn setup_ym2151() -> Ym2151 {
    let mut chip = Ym2151::new();
    chip.reset();
    chip
}

// Operator register offset for OPM: channel in bits 0-2, operator in bits 3-4.
fn opm_op_offset(channel: u8, op: u8) -> u8 {
    channel + (op << 3)
}

/// Issues the register writes of a simple 4-operator OPM tone through `write`.
fn opm_simple_tone(write: &mut impl FnMut(u8, u8), channel: u8, algorithm: u8, feedback: u8) {
    let pan_fb_algo = 0xC0 | (feedback << 3) | (algorithm & 0x07);
    write(0x20 + channel, pan_fb_algo);
    for op in 0..4u8 {
        let off = opm_op_offset(channel, op);
        write(0x40 + off, 0x01); // DT1=0, MUL=1
        write(0x60 + off, 0x00); // TL=0
        write(0x80 + off, 0x1F); // KS=0, AR=31
        write(0xA0 + off, 0x00); // AMS-EN=0, D1R=0
        write(0xC0 + off, 0x00); // DT2=0, D2R=0
        write(0xE0 + off, 0x0F); // D1L=0, RR=15
    }
    write(0x28 + channel, 0x4A); // key code
    write(0x30 + channel, 0x00); // key fraction
}

fn setup_ym2151_simple_tone(chip: &mut Ym2151, channel: u8, algorithm: u8, feedback: u8) {
    opm_simple_tone(
        &mut |address, data| write_reg_ym2151(chip, address, data),
        channel,
        algorithm,
        feedback,
    );
}

fn key_on_ym2151(chip: &mut Ym2151, channel: u8) {
    write_reg_ym2151(chip, 0x08, 0x78 | (channel & 0x07));
}

fn assert_samples_2(actual: &[[i32; 2]], expected: &[[i32; 2]]) {
    assert_eq!(
        actual.len(),
        expected.len(),
        "sample count mismatch: got {}, expected {}",
        actual.len(),
        expected.len()
    );
    for (i, (got, exp)) in actual.iter().zip(expected.iter()).enumerate() {
        assert_eq!(
            got, exp,
            "sample {i} mismatch: got {got:?}, expected {exp:?}"
        );
    }
}

#[test]
fn silence_after_reset() {
    let mut chip = setup_ym2151();
    let samples = generate_2_opm(&mut chip, golden::SILENCE.len());
    assert_samples_2(&samples, golden::SILENCE);
}

#[test]
fn single_tone_algo7() {
    let mut chip = setup_ym2151();
    setup_ym2151_simple_tone(&mut chip, 0, 7, 0);
    key_on_ym2151(&mut chip, 0);
    let samples = generate_2_opm(&mut chip, golden::TONE_ALGO7.len());
    assert_samples_2(&samples, golden::TONE_ALGO7);
}

#[test]
fn tone_algo4_with_feedback() {
    let mut chip = setup_ym2151();
    setup_ym2151_simple_tone(&mut chip, 0, 4, 5);
    key_on_ym2151(&mut chip, 0);
    let samples = generate_2_opm(&mut chip, golden::TONE_ALGO4_FB.len());
    assert_samples_2(&samples, golden::TONE_ALGO4_FB);
}

#[test]
fn lfo_phase_modulation() {
    let mut chip = setup_ym2151();
    write_reg_ym2151(&mut chip, 0x18, 0x80); // LFO frequency
    write_reg_ym2151(&mut chip, 0x19, 0xFF); // PM depth (bit7=1)
    write_reg_ym2151(&mut chip, 0x1B, 0x00); // LFO waveform: sawtooth
    setup_ym2151_simple_tone(&mut chip, 0, 7, 0);
    write_reg_ym2151(&mut chip, 0x38, 0x70); // PMS=7, AMS=0
    key_on_ym2151(&mut chip, 0);
    let samples = generate_2_opm(&mut chip, golden::LFO_PM.len());
    assert_samples_2(&samples, golden::LFO_PM);
}

#[test]
fn noise_on_channel_7() {
    let mut chip = setup_ym2151();
    write_reg_ym2151(&mut chip, 0x0F, 0x90); // noise enable + frequency
    setup_ym2151_simple_tone(&mut chip, 7, 7, 0);
    key_on_ym2151(&mut chip, 7);
    let samples = generate_2_opm(&mut chip, golden::NOISE.len());
    assert_samples_2(&samples, golden::NOISE);
}
