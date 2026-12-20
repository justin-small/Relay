#pragma once

// The headset's arithmetic, with no ESP-IDF in it so the native checks can run it: the AirPods microphone's
// 64 kHz down to talk's 24 kHz, gain, and the volume a percentage means.

#include <cmath>
#include <cstddef>
#include <cstdint>

// 0..100 on the screen to the radio's 0..255.
inline uint8_t headset_volume_255(int percent)
{
    const int p = percent < 0 ? 0 : percent > 100 ? 100 : percent;
    return static_cast<uint8_t>((p * 255 + 50) / 100);
}

inline int16_t headset_clip(int32_t v)
{
    return static_cast<int16_t>(v > 32767 ? 32767 : v < -32768 ? -32768 : v);
}

// `percent` of the signal: 100 leaves it, 400 is four times as loud, clipped at full scale.
inline void headset_gain(int16_t *pcm, size_t n, int percent)
{
    for (size_t i = 0; i < n; ++i) {
        pcm[i] = headset_clip(static_cast<int32_t>(pcm[i]) * percent / 100);
    }
}

// 64 kHz to 24 kHz: three samples out for every eight in, through a windowed-sinc low pass at 11 kHz.
class headset_resampler {
public:
    static constexpr int kUp = 3;
    static constexpr int kDown = 8;
    static constexpr int kTaps = 48;   // per phase

    headset_resampler()
    {
        constexpr float kPi = 3.14159265f;
        constexpr int kLen = kUp * kTaps;
        const float cutoff = 11000.0f / (64000.0f * kUp);
        for (int i = 0; i < kLen; ++i) {
            const float t = static_cast<float>(i) - (kLen - 1) / 2.0f;
            const float x = 2.0f * kPi * cutoff * t;
            const float sinc = x == 0.0f ? 1.0f : std::sin(x) / x;
            const float window = 0.54f - 0.46f * std::cos(2.0f * kPi * i / (kLen - 1));
            h_[i] = 2.0f * cutoff * kUp * sinc * window;
        }
    }

    // Takes `n` samples at 64 kHz and writes what they make at 24 kHz into `out`, which holds at least
    // `n * 3 / 8 + 1`. Returns how many.
    size_t run(const int16_t *in, size_t n, int16_t *out)
    {
        size_t made = 0;
        for (size_t i = 0; i < n; ++i) {
            hist_[at_] = in[i];
            at_ = (at_ + 1) % kTaps;
            // Outputs that fall between this input and the next, on the 3x grid.
            while (phase_ < kUp) {
                float sum = 0.0f;
                for (int k = 0; k < kTaps; ++k) {
                    sum += h_[phase_ + kUp * k] * hist_[(at_ - 1 - k + 2 * kTaps) % kTaps];
                }
                out[made++] = headset_clip(static_cast<int32_t>(std::lroundf(sum)));
                phase_ += kDown;
            }
            phase_ -= kUp;
        }
        return made;
    }

private:
    float h_[kUp * kTaps] = {};
    int16_t hist_[kTaps] = {};
    int at_ = 0;
    int phase_ = 0;
};
