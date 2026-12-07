# Voice model for tests

`campplus_en_voxceleb_16k.onnx`: 3D-Speaker CAM++ speaker embedding, English (VoxCeleb), 16 kHz, 80-band fbank in, 512 numbers out, 29 MB.
Model: https://www.modelscope.cn/models/iic/speech_campplus_sv_en_voxceleb_16k (Alibaba / 3D-Speaker, Apache-2.0).
ONNX export as published by k2-fsa/sherpa-onnx (release `speaker-recongition-models`, `3dspeaker_speech_campplus_sv_en_voxceleb_16k.onnx`).

The tests in `tests/voice.rs` and `tests/roster.rs` run it for real. A server installs the same file as `<state folder>/talkback/voice/model.onnx`.
