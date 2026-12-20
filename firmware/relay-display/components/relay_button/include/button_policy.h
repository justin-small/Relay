#pragma once

// What a press of the BOOT button asks for, by how long it is held:
//
//   let go before 5 s        `power`: turn the panel off (the caller turns an off panel on the same way)
//   let go from 5 s to 15 s  `recover`: open the setup network
//   still down at 15 s       `factory_reset`: erase everything, while the button is held
//
// Nothing happens while the button is down until the reset, so a person who reads the warning on the screen
// and lets go has erased nothing. Pure: the caller reads the pin and the monotonic clock and passes them in,
// so `test_native.cpp` drives it with a fake clock and a scripted level, and no ESP-IDF is needed.

#include <cstdint>

namespace button {

// Let go after this long, and the press asks for the setup network rather than for off.
constexpr int64_t kRecoverHoldMs = 5000;

// **Held on to fifteen seconds, the press is a factory reset.** It wipes everything, so it is the longest
// gesture there is, and the screen counts down to it.
constexpr int64_t kFactoryResetHoldMs = 15000;

// Each press reports at most one of these.
enum class Event { none, power, recover, factory_reset };

// A level is believed only after it has been stable this long. A mechanical switch bounces for a few
// milliseconds on every press and release, and a bounce must not start or end a hold.
constexpr int64_t kDebounceMs = 50;

// One button, sampled at a steady rate by the caller. `sample` takes the time in milliseconds on the
// monotonic clock and whether the button is pressed.
//
// **A press that is already down at the first sample does not count, held or released.** BOOT is a strapping
// pin: holding it across a reset selects the ROM's download mode, so a button that is down at power-on
// belongs to the bootloader, not to this firmware.
class Hold {
public:
    Event sample(int64_t now_ms, bool pressed)
    {
        if (!started_) {
            started_ = true;
            level_ = pressed;
            raw_ = pressed;
            raw_since_ms_ = now_ms;
            return Event::none;
        }

        // Track the raw level and when it last changed. A flip back before the debounce window closes
        // restarts `raw_since_ms_` and leaves `level_` alone, so the hold is not reset by a bounce.
        if (pressed != raw_) {
            raw_ = pressed;
            raw_since_ms_ = now_ms;
        }
        if (raw_ != level_ && now_ms - raw_since_ms_ >= kDebounceMs) {
            level_ = raw_;
            if (level_) {
                held_since_ms_ = raw_since_ms_;
                armed_ = true;
            } else if (armed_) {
                armed_ = false;
                return raw_since_ms_ - held_since_ms_ >= kRecoverHoldMs ? Event::recover : Event::power;
            }
        }

        if (level_ && armed_ && now_ms - held_since_ms_ >= kFactoryResetHoldMs) {
            armed_ = false;
            return Event::factory_reset;
        }
        return Event::none;
    }

    // How long the press that can still report an event has been down, or -1 with none: for the warning.
    int64_t held_ms(int64_t now_ms) const { return level_ && armed_ ? now_ms - held_since_ms_ : -1; }

private:
    bool started_ = false;
    bool level_ = false;        // the debounced level: true while the button is down
    bool raw_ = false;          // the level as last sampled
    bool armed_ = false;        // the press down now has not reported yet; never set by a press held at boot
    int64_t raw_since_ms_ = 0;  // when `raw_` last changed
    int64_t held_since_ms_ = 0; // when the debounced press began, on the raw change that started it
};

}  // namespace button
