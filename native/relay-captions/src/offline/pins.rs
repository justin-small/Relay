//! What Talkback's speaker labels download: `parakeet.cpp`'s library for this kind of computer and Nemotron 3 Diarization
//! (OpenMDW 1.1), each with the SHA-256 it must have.

pub(super) const DIAR_MODEL_URL: &str = "https://huggingface.co/mudler/Nemotron-3-Diarization-GGUF/resolve/4ff894d7390caf5833f7d5520494847a7b377797/nemotron-3-diarization-q8_0.gguf";
pub(super) const DIAR_MODEL_SHA256: &str = "5fc242eae535d7b4ab59fd019b6fff2731b9772508b235cec89f44b1b1cc66d9";

/// `(system, architecture, archive, SHA-256)`.
pub(super) const LIBRARIES: [(&str, &str, &str, &str); 5] = [
    ("linux", "x86_64", "linux-cpu-x64.tar.gz", "5a2b439e83d1b6ab66c55bcfc48751ee48e53727d5b3ea33a6bc0e8626f1397c"),
    ("linux", "aarch64", "linux-cpu-arm64.tar.gz", "d9e56bab07f87b6c05593a039f7cfe5b6033995da80f21721f167bfb41698c42"),
    ("macos", "x86_64", "macos-cpu-x64.tar.gz", "4575814a5abb2d8d78b657750a3418cf2178765aa8f2f4ebfd692bf78fda9e7d"),
    ("macos", "aarch64", "macos-metal-arm64.tar.gz", "1847118600359355c899619e263275d83b59f81dcc34fcca6ba4e6b9aac67db0"),
    ("windows", "x86_64", "win-cpu-x64.zip", "95b41515efeab246094d1793a1c0a12d727bc1cc01e4c28fe37a16a994b26774"),
];
