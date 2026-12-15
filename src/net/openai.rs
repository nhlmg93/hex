//! Blocking OpenAI speech transcription for 16 kHz mono PCM audio.
//!
//! The API key comes from `OPENAI_API_KEY`, or from the systemd credential
//! file named by `HEX_OPENAI_KEY_FILE`. Credentials, audio, and transcript
//! text are never logged.

use std::fs::File;
use std::io::{Cursor, Read, Write};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const ENDPOINT: &str = "https://api.openai.com/v1/audio/transcriptions";
const MODEL: &str = "gpt-transcribe";
const SAMPLE_RATE: u32 = 16_000;
const MAX_SAMPLES: usize = 16_000 * 60 * 10;
const MAX_WAV_BYTES: usize = 25 * 1024 * 1024;
const MAX_RESPONSE_BYTES: usize = 1024 * 1024;
const MAX_KEY_BYTES: usize = 8 * 1024;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const HEADER_TIMEOUT: Duration = Duration::from_secs(45);
const BODY_TIMEOUT: Duration = Duration::from_secs(45);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(45);

/// Transcribes 16 kHz mono PCM `samples` in `[-1, 1]` to text through
/// OpenAI's `gpt-transcribe` model. Errors are sanitized and never contain
/// the API key, audio, or transcript.
pub(crate) fn transcribe(samples: &[f32]) -> Result<String, String> {
    let key = api_key()?;
    let wav = encode_wav(samples)?;
    let boundary = boundary(&wav);
    let body = multipart_body(&boundary, &wav)?;
    let content_type = format!("multipart/form-data; boundary={boundary}");
    let authorization = format!("Bearer {key}");
    drop(key);

    let agent = crate::net::agent(ENDPOINT, |config| {
        config
            .https_only(true)
            .max_redirects(0)
            .http_status_as_error(false)
            .timeout_global(Some(REQUEST_TIMEOUT))
            .timeout_connect(Some(CONNECT_TIMEOUT))
            .timeout_recv_response(Some(HEADER_TIMEOUT))
            .timeout_recv_body(Some(BODY_TIMEOUT))
    });
    let mut response = agent
        .post(ENDPOINT)
        .header("Authorization", authorization.as_str())
        .header("Content-Type", content_type.as_str())
        .header("Accept", "application/json")
        .header("User-Agent", "Hex")
        .send(body.as_slice())
        .map_err(|error| crate::net::unreachable(ENDPOINT, &error))?;

    let status = response.status().as_u16();
    if !(200..300).contains(&status) {
        return Err(status_error(status));
    }

    let mut answer = Vec::new();
    response
        .body_mut()
        .as_reader()
        .take((MAX_RESPONSE_BYTES + 1) as u64)
        .read_to_end(&mut answer)
        .map_err(|_| "Couldn't read OpenAI's answer".to_owned())?;
    if answer.len() > MAX_RESPONSE_BYTES {
        return Err("OpenAI's answer was too large".to_owned());
    }

    let parsed: serde_json::Value = serde_json::from_slice(&answer)
        .map_err(|_| "OpenAI's answer wasn't valid JSON".to_owned())?;
    parsed
        .get("text")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| "OpenAI's answer didn't include a transcription".to_owned())
}

fn api_key() -> Result<String, String> {
    if let Ok(value) = std::env::var("OPENAI_API_KEY")
        && !value.trim().is_empty()
    {
        return validate_key(&value);
    }
    let path = std::env::var("HEX_OPENAI_KEY_FILE").map_err(|_| {
        "No OpenAI API key is set (OPENAI_API_KEY or HEX_OPENAI_KEY_FILE)".to_owned()
    })?;
    let path = path.trim();
    if path.is_empty() {
        return Err("HEX_OPENAI_KEY_FILE isn't set".to_owned());
    }
    let file = File::open(path).map_err(|_| "Couldn't read the OpenAI key file".to_owned())?;
    let mut bytes = Vec::new();
    file.take((MAX_KEY_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| "Couldn't read the OpenAI key file".to_owned())?;
    if bytes.len() > MAX_KEY_BYTES {
        return Err("The OpenAI key file is too large".to_owned());
    }
    let text =
        String::from_utf8(bytes).map_err(|_| "The OpenAI key file isn't valid UTF-8".to_owned())?;
    validate_key(&text)
}

fn validate_key(raw: &str) -> Result<String, String> {
    let key = raw.trim();
    if key.is_empty() {
        return Err("The OpenAI API key is empty".to_owned());
    }
    if key.len() > MAX_KEY_BYTES {
        return Err("The OpenAI API key is too long".to_owned());
    }
    if key.bytes().any(|byte| !(0x21..=0x7e).contains(&byte)) {
        return Err("The OpenAI API key contains invalid characters".to_owned());
    }
    Ok(key.to_owned())
}

fn encode_wav(samples: &[f32]) -> Result<Vec<u8>, String> {
    if samples.is_empty() {
        return Err("No audio to transcribe".to_owned());
    }
    if samples.len() > MAX_SAMPLES {
        let limit = SAMPLE_RATE * 10 * 60;
        return Err(format!(
            "Audio is too long to transcribe (max {} seconds)",
            limit / SAMPLE_RATE
        ));
    }
    let expected = 44usize.saturating_add(samples.len().saturating_mul(2));
    if expected > MAX_WAV_BYTES {
        return Err("Audio is too large to send to OpenAI".to_owned());
    }

    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: SAMPLE_RATE,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut cursor = Cursor::new(Vec::with_capacity(expected));
    {
        let mut writer = hound::WavWriter::new(&mut cursor, spec)
            .map_err(|_| "Couldn't encode the audio as WAV".to_owned())?;
        for &sample in samples {
            let value = if sample.is_finite() {
                (sample.clamp(-1.0, 1.0) * f32::from(i16::MAX)).round() as i16
            } else {
                0
            };
            writer
                .write_sample(value)
                .map_err(|_| "Couldn't encode the audio as WAV".to_owned())?;
        }
        writer
            .finalize()
            .map_err(|_| "Couldn't encode the audio as WAV".to_owned())?;
    }

    let wav = cursor.into_inner();
    if wav.is_empty() || wav.len() > MAX_WAV_BYTES {
        return Err("Couldn't encode the audio as WAV".to_owned());
    }
    Ok(wav)
}

fn boundary(wav: &[u8]) -> String {
    let seed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0)
        ^ (u128::from(std::process::id()) << 64);
    let mut counter = 0u32;
    loop {
        let candidate = format!("----hex{seed:032x}{counter:08x}");
        if !wav
            .windows(candidate.len())
            .any(|window| window == candidate.as_bytes())
        {
            return candidate;
        }
        counter = counter.wrapping_add(1);
    }
}

fn multipart_body(boundary: &str, wav: &[u8]) -> Result<Vec<u8>, String> {
    let header = format!(
        "--{boundary}\r\n\
         Content-Disposition: form-data; name=\"model\"\r\n\r\n\
         {MODEL}\r\n\
         --{boundary}\r\n\
         Content-Disposition: form-data; name=\"file\"; filename=\"audio.wav\"\r\n\
         Content-Type: audio/wav\r\n\r\n"
    );
    let trailer = format!("\r\n--{boundary}--\r\n");
    let capacity = header
        .len()
        .saturating_add(wav.len())
        .saturating_add(trailer.len());
    let mut body = Vec::with_capacity(capacity);
    body.write_all(header.as_bytes())
        .map_err(|_| "Couldn't prepare the audio upload".to_owned())?;
    body.write_all(wav)
        .map_err(|_| "Couldn't prepare the audio upload".to_owned())?;
    body.write_all(trailer.as_bytes())
        .map_err(|_| "Couldn't prepare the audio upload".to_owned())?;
    Ok(body)
}

fn status_error(status: u16) -> String {
    match status {
        300..=399 => "OpenAI redirected the request, which Hex doesn't follow".to_owned(),
        401 => "OpenAI rejected the API key".to_owned(),
        403 => "OpenAI refused the request (check the API key's permissions)".to_owned(),
        404 => "OpenAI's transcription model isn't available for this API key".to_owned(),
        413 => "The audio is too large for OpenAI transcription".to_owned(),
        429 => "OpenAI rate limited the request; try again shortly".to_owned(),
        500..=599 => "OpenAI's service is unavailable right now".to_owned(),
        _ => format!("OpenAI answered HTTP {status}"),
    }
}
