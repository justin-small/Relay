#pragma once

// The SHA-256 of a downloaded image (`firmware_update.cpp`), under both ESP-IDF versions the firmware is built with:
// 6.x has mbedTLS 4, whose hashes are reached through PSA, and 5.4 (the CrowPanel) has `mbedtls_sha256`.
// A zeroed `image_hash` is ready for `start`.

#include <cstddef>
#include <cstdint>
#include <cstring>

#include "esp_idf_version.h"

#if ESP_IDF_VERSION_MAJOR >= 6

#include "psa/crypto.h"

struct image_hash {
    psa_hash_operation_t op;

    void start()
    {
        psa_crypto_init();
        psa_hash_abort(&op);
        psa_hash_setup(&op, PSA_ALG_SHA_256);
    }
    // A failed step leaves the operation unusable, so `finish` fails and the image is refused.
    void update(const uint8_t *data, size_t n) { psa_hash_update(&op, data, n); }
    void finish(uint8_t (&digest)[32])
    {
        size_t len = 0;
        if (psa_hash_finish(&op, digest, sizeof digest, &len) != PSA_SUCCESS) {
            std::memset(digest, 0, sizeof digest);
        }
    }
    void release() { psa_hash_abort(&op); }
};

#else

#include "mbedtls/sha256.h"

struct image_hash {
    mbedtls_sha256_context ctx;

    void start()
    {
        mbedtls_sha256_init(&ctx);
        mbedtls_sha256_starts(&ctx, 0);
    }
    void update(const uint8_t *data, size_t n) { mbedtls_sha256_update(&ctx, data, n); }
    void finish(uint8_t (&digest)[32]) { mbedtls_sha256_finish(&ctx, digest); }
    void release() { mbedtls_sha256_free(&ctx); }
};

#endif
