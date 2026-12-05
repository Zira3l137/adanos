//! Plays the dialogues' voices, one at a time. The sound device is opened the first time one
//! plays, so a machine without one only finds out then.

use std::num::NonZero;

use adanos_content::voice::Sound;
use gpui_kit::App;
use rodio::DeviceSinkBuilder;
use rodio::MixerDeviceSink;
use rodio::Player;
use rodio::buffer::SamplesBuffer;

#[derive(Default)]
pub struct Voices {
    device: Option<MixerDeviceSink>,
    player: Option<Player>,
    /// The voice file playing, like `DIA_XARDAS_HELLO_14_00.WAV`.
    playing: Option<String>,
    /// Counts the sounds started, so that the end of a stopped one is not taken for the end of
    /// the one after it.
    started: u64,
}

impl gpui_kit::Global for Voices {}

impl Voices {
    pub fn playing(cx: &App) -> Option<&str> {
        cx.try_global::<Self>()?.playing.as_deref()
    }

    /// Plays a sound in place of the one playing, giving the number to pass to
    /// [`ended`](Self::ended) once it has had time to end.
    pub fn play(&mut self, name: String, sound: Sound) -> Result<u64, String> {
        self.stop();
        let (Some(channels), Some(rate)) =
            (NonZero::new(sound.channels), NonZero::new(sound.sample_rate))
        else {
            return Err("it has no channels".into());
        };
        if self.device.is_none() {
            let mut device = DeviceSinkBuilder::open_default_sink().map_err(|e| report(&e))?;
            device.log_on_drop(false);
            self.device = Some(device);
        }
        let device = self.device.as_ref().expect("the device was opened above");
        let player = Player::connect_new(device.mixer());
        player.append(SamplesBuffer::new(channels, rate, sound.samples));
        self.player = Some(player);
        self.playing = Some(name);
        Ok(self.started)
    }

    pub fn stop(&mut self) {
        if let Some(player) = self.player.take() {
            player.stop();
        }
        self.playing = None;
        self.started += 1;
    }

    pub fn ended(&mut self, started: u64) {
        if self.started == started {
            self.player = None;
            self.playing = None;
        }
    }
}

fn report(error: &dyn std::error::Error) -> String {
    let mut report = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        report.push_str(": ");
        report.push_str(&cause.to_string());
        source = cause.source();
    }
    report
}
