# Voice fixtures

Real recordings of 16 different people, four 4-second clips each (`<speaker>_<n>.flac`, 16 kHz mono), tagged in `manifest.json` with the LibriSpeech speaker
id, the source file and the offset. `reference.json` holds the unit voice prints that sherpa-onnx computes for four of them with the same model, so
`tests/voice.rs` can check this crate's features and inference against an independent implementation.

Source: Mini LibriSpeech `dev-clean-2` (https://www.openslr.org/31/), derived from LibriSpeech (Panayotov, Chen, Povey, Khudanpur, ICASSP 2015), licence
CC BY 4.0 (https://creativecommons.org/licenses/by/4.0/). The clips are cut and resampled; nothing else is changed.
