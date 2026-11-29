//! Sends the sound chip's output to the computer's speakers.
//!
//! The emulator produces 800 samples per frame (48 kHz ÷ 60) and pushes them
//! into a queue; the audio thread pulls from it, resampling to whatever rate
//! the sound card wants.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};
use pulsar_core::sound::SAMPLE_RATE;

/// Most samples allowed to queue up (0.1 s) before old ones are dropped,
/// which keeps sound in step with the picture.
const MAX_QUEUED: usize = SAMPLE_RATE as usize / 10;

type Queue = Arc<Mutex<VecDeque<f32>>>;

pub struct Audio {
    _stream: cpal::Stream,
    queue: Queue,
}

impl Audio {
    /// Opens the default output device.
    pub fn new() -> Result<Self, String> {
        let host = cpal::default_host();
        let device = host
            .default_output_device()
            .ok_or("no audio output device")?;
        let supported = device.default_output_config().map_err(|e| e.to_string())?;
        let config = cpal::StreamConfig {
            channels: supported.channels(),
            sample_rate: supported.sample_rate(),
            buffer_size: cpal::BufferSize::Default,
        };
        let queue: Queue = Arc::new(Mutex::new(VecDeque::new()));
        let stream = match supported.sample_format() {
            SampleFormat::F32 => build::<f32>(&device, config, queue.clone()),
            SampleFormat::I16 => build::<i16>(&device, config, queue.clone()),
            SampleFormat::U16 => build::<u16>(&device, config, queue.clone()),
            SampleFormat::I32 => build::<i32>(&device, config, queue.clone()),
            other => return Err(format!("unsupported sample format {other:?}")),
        }?;
        stream.play().map_err(|e| e.to_string())?;
        Ok(Audio {
            _stream: stream,
            queue,
        })
    }

    /// Queues mono samples for playback.
    pub fn push(&self, samples: &[f32]) {
        if let Ok(mut q) = self.queue.lock() {
            q.extend(samples);
            while q.len() > MAX_QUEUED {
                q.pop_front();
            }
        }
    }
}

fn build<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    queue: Queue,
) -> Result<cpal::Stream, String>
where
    T: SizedSample + FromSample<f32>,
{
    let channels = config.channels as usize;
    let step = SAMPLE_RATE as f64 / config.sample_rate as f64;
    let mut pos = 0.0f64;
    let mut current = 0.0f32;
    device
        .build_output_stream::<T, _, _>(
            config,
            move |data: &mut [T], _| {
                let mut q = queue.lock().ok();
                for frame in data.chunks_mut(channels) {
                    pos += step;
                    while pos >= 1.0 {
                        pos -= 1.0;
                        current = q.as_mut().and_then(|q| q.pop_front()).unwrap_or(0.0);
                    }
                    for s in frame.iter_mut() {
                        *s = T::from_sample(current);
                    }
                }
            },
            |e| eprintln!("audio error: {e}"),
            None,
        )
        .map_err(|e| e.to_string())
}
