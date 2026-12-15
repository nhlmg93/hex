# OpenAI dictation (Linux fork only)

Unlike upstream Hex, this fork can send finished microphone dictations to OpenAI. It is **off by default**. With the flag enabled, normal and raw paste and print dictations (including `hex dictation stop --print`) send up to 10 minutes of mono 16 kHz WAV to `https://api.openai.com/v1/audio/transcriptions` using `gpt-transcribe`. This uses paid API quota, not a ChatGPT session. No vocabulary, screen context or prior transcripts are added to the request. OpenAI's data policies apply. Cancellation cannot retract audio already sent.

Install the normal local model with `hex model install` first. It remains necessary for listener readiness and local previews. Live typing is disabled while cloud dictation is active. File transcription, meetings, local API dictation and interrupted copy-only captures stay local. Accepted clips run in order on the output worker, with a 45-second request timeout. Errors are reported without retrying locally. Normal Hex history, post-processing and optional recording settings still apply.

## Enable on a user service

Store only the API key in `~/.config/hex/openai.key` (private directory, mode 0600 file). Do not paste secrets into shell commands, logs or the repository. Add `~/.config/systemd/user/hex.service.d/openai.conf`:

```ini
[Service]
Environment=HEX_LABS_OPENAI_DICTATION=1
LoadCredential=openai_key:%h/.config/hex/openai.key
Environment=HEX_OPENAI_KEY_FILE=%d/openai_key
UnsetEnvironment=OPENAI_API_KEY
```

Run `systemctl --user daemon-reload && systemctl --user restart hex.service` when idle. For standalone launches, the process accepts `OPENAI_API_KEY` before `HEX_OPENAI_KEY_FILE`. The flag must be set on the service, not just the CLI client. To return to local-only operation, remove the drop-in and repeat the reload/restart.

On Omarchy, keep the existing `omarchy-dictation` bindings (for example F9 hold and Ctrl+Super+X toggle). The Hex adapter uses printed output and Omarchy's terminal-aware paste. Do not install the upstream binary over this fork.
