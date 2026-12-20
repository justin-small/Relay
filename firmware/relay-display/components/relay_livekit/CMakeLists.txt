# LiveKit's ESP32 SDK 0.3.13 (Apache-2.0), cut to sound only for ESP-IDF 6.1; see README.md.
idf_build_get_property(target IDF_TARGET)
if(NOT target STREQUAL "esp32p4")
    idf_component_register()
    return()
endif()

idf_component_register(
    SRC_DIRS core protocol
    PRIV_INCLUDE_DIRS core protocol
    INCLUDE_DIRS include
    REQUIRES esp_peer esp_netif
    PRIV_REQUIRES espressif__esp_websocket_client khash nanopb cjson mbedtls esp_timer)
target_compile_definitions(${COMPONENT_LIB} PUBLIC "LIVEKIT_SDK_VERSION=\"0.3.13\"")
