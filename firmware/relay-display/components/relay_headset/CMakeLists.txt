# The panel's Bluetooth headset (include/relay_headset.h). The host stack is from
# github.com/ernimen7/esp32-p4-c6-le-audio (MIT, LICENSE); the radio's half is in firmware/relay-radio.
#
# The AirPods microphone needs an AAC-ELD decoder: FDK AAC, fetched when the build is configured and not kept in
# this repository. Its licence (NOTICE, copied beside the build) lets it be distributed with its source on offer;
# it grants no patent licence.
idf_build_get_property(target IDF_TARGET)
if(NOT target STREQUAL "esp32p4")
    idf_component_register(SRCS "src/headset_stub.cpp" INCLUDE_DIRS "include")
    return()
endif()

set(radio "${CMAKE_CURRENT_LIST_DIR}/../../../relay-radio")
set(fdk "${CMAKE_BINARY_DIR}/fdk-aac")
set(fdk_dirs libAACdec libSBRdec libFDK libSYS libPCMutils libMpegTPDec libDRCdec libArithCoding libSACdec)
set(fdk_srcs "")
set(fdk_incs "")
if(NOT CMAKE_BUILD_EARLY_EXPANSION)
    if(NOT EXISTS "${fdk}/NOTICE")
        set(archive "$ENV{RELAY_FDK_ARCHIVE}")
        if(NOT archive)
            set(archive "${CMAKE_BINARY_DIR}/fdk-aac_2.0.3.orig.tar.gz")
            file(DOWNLOAD "https://deb.debian.org/debian/pool/non-free/f/fdk-aac/fdk-aac_2.0.3.orig.tar.gz" "${archive}"
                 EXPECTED_HASH SHA256=e25671cd96b10bad896aa42ab91a695a9e573395262baed4e4a2ff178d6a3a78 TLS_VERIFY ON)
        endif()
        file(SHA256 "${archive}" sum)
        if(NOT sum STREQUAL "e25671cd96b10bad896aa42ab91a695a9e573395262baed4e4a2ff178d6a3a78")
            message(FATAL_ERROR "${archive} is not FDK AAC 2.0.3")
        endif()
        file(ARCHIVE_EXTRACT INPUT "${archive}" DESTINATION "${CMAKE_BINARY_DIR}/fdk-unpack")
        file(GLOB top "${CMAKE_BINARY_DIR}/fdk-unpack/*")
        file(RENAME "${top}" "${fdk}")
    endif()
    foreach(d ${fdk_dirs})
        file(GLOB s "${fdk}/${d}/src/*.cpp")
        list(APPEND fdk_srcs ${s})
        list(APPEND fdk_incs "${fdk}/${d}/include")
    endforeach()
endif()

idf_component_register(
    SRCS "src/headset.cpp" "src/sbc_enc.c" "src/btc_lmp.cpp" "src/btc_l2cap_avdtp.cpp" "src/btc_host.cpp"
         "src/btc_hosted.c" "${radio}/br_ll/br_crypto.c" "${radio}/br_ll/br_proto.c" "${radio}/br_ll/br_hop.c"
         ${fdk_srcs}
    INCLUDE_DIRS "include"
    PRIV_INCLUDE_DIRS "src" "${radio}/br_ll" ${fdk_incs}
    REQUIRES esp_common
    PRIV_REQUIRES espressif__esp_hosted esp_wifi esp_driver_sdmmc esp_timer esp_pm mbedtls pthread freertos log heap
                  esp_hw_support nvs_flash esp_netif)
if(fdk_srcs)
    set_source_files_properties(${fdk_srcs} PROPERTIES COMPILE_OPTIONS "-O2;-w")
endif()

# The radio firmware the settings page can send to the ESP32-C6: built by firmware/relay-radio/build.sh, which
# leaves it here. A build without it says so on the screen.
# An incremental build must reconfigure when the optional binary appears or disappears.
if(CMAKE_BUILD_EARLY_EXPANSION)
    return()
endif()
file(GLOB image CONFIGURE_DEPENDS "${CMAKE_CURRENT_LIST_DIR}/radio/network_adapter.bin")
if(image)
    target_add_binary_data(${COMPONENT_LIB} "${image}" BINARY)
    target_compile_definitions(${COMPONENT_LIB} PRIVATE RELAY_HAS_RADIO_IMAGE=1)
else()
    message(WARNING "No radio firmware at ${CMAKE_CURRENT_LIST_DIR}/radio/network_adapter.bin: this panel cannot set up Bluetooth headsets. "
                    "Run firmware/relay-radio/build.sh first.")
endif()
