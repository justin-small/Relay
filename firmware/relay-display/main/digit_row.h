#pragma once

// A time in large digits, as the timers view and the clock view draw it. The digits sit in fixed-width cells, one
// label each, because the font's digits are proportional and a ticking "1" would otherwise shift its neighbours.
// Only the digit that changed is redrawn. Every function runs on the LVGL task under `screen_lock`.

#include <cstdint>
#include <cstring>

#include "lvgl.h"
#include "pp_format.h"
#include "pp_view_util.h"
#include "ui_fonts.h"

namespace ppv {

constexpr int kDigitCells = 8;   // "-0:00:00" is the longest text

inline const lv_font_t *digit_font(int index)
{
    switch (index) {
    case 0: return &relay_digits_140;
    case 1: return &relay_digits_80;
    default: return &lv_font_montserrat_48;
    }
}

struct digit_row {
    lv_obj_t *cell[kDigitCells] = {};
    char shown[kDigitCells + 1] = {};   // what the cells say now
    int placed = -1;                    // how many cells are laid out (the text's length), -1 for none
    int font = 0;                       // an index into kPpDigitFont
    int width = 0;
    int y = 0;                          // the digits' top within the box, kept here: see place

    void build(lv_obj_t *box, int font_index, int w, int top)
    {
        *this = digit_row();
        font = font_index;
        width = w;
        y = top;
        for (lv_obj_t *&l : cell) {
            l = ppv::text(box, digit_font(font), 0xFFFFFF);
            lv_obj_set_style_text_align(l, LV_TEXT_ALIGN_CENTER, 0);
            lv_obj_set_pos(l, 0, y);
            lv_label_set_long_mode(l, LV_LABEL_LONG_CLIP);
            lv_label_set_text(l, "");
            lv_obj_add_flag(l, LV_OBJ_FLAG_HIDDEN);
        }
    }

    // Lay out the cells for a text of this length, once, when the length changes.
    void place(const char *words)
    {
        const pp_digit_font &f = kPpDigitFont[font];
        int x[kDigitCells];
        int cw[kDigitCells];
        const int n = pp_timer_cells(words, f, width, x, cw, kDigitCells);
        for (int c = 0; c < kDigitCells; ++c) {
            if (c < n) {
                // Not lv_obj_get_y(): that is the laid-out position, still 0 for a cell made this tick, which put
                // the digits on top of the timer's name (seen on the CrowPanel, 2026-11-13).
                lv_obj_set_pos(cell[c], x[c], y);
                lv_obj_set_size(cell[c], cw[c], f.line);
                ppv::set_shown(cell[c], true);
            } else {
                ppv::set_shown(cell[c], false);
                shown[c] = '\0';
            }
        }
        placed = n;
    }

    void show(const char *words)
    {
        const int n = static_cast<int>(strnlen(words, kDigitCells));
        if (n != placed) {
            place(words);
        }
        char one[2] = {};
        for (int c = 0; c < n; ++c) {
            if (shown[c] != words[c]) {
                one[0] = words[c];
                lv_label_set_text(cell[c], one);
                shown[c] = words[c];
            }
        }
    }

    void colour(uint32_t rgb)
    {
        for (lv_obj_t *l : cell) {
            ppv::set_colour(l, rgb);
        }
    }
};

}  // namespace ppv
