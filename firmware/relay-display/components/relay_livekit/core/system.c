/*
 * Copyright 2025 LiveKit, Inc.
 *
 * Licensed under the Apache License, Version 2.0 (the "License");
 * you may not use this file except in compliance with the License.
 * You may obtain a copy of the License at
 *
 *     http://www.apache.org/licenses/LICENSE-2.0
 *
 * Unless required by applicable law or agreed to in writing, software
 * distributed under the License is distributed on an "AS IS" BASIS,
 * WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
 * See the License for the specific language governing permissions and
 * limitations under the License.
 */

#include "system.h"

// Relay: the tasks are made with their stacks in core/lk_os.h, so there is nothing to schedule here.
static bool init_performed = false;

esp_err_t system_init(void)
{
    init_performed = true;
    return ESP_OK;
}

bool system_init_is_done(void)
{
    return init_performed;
}
