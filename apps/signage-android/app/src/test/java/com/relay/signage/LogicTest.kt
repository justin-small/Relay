package com.relay.signage

import org.json.JSONObject
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import java.io.File
import java.io.InputStream

class LogicTest {
    @Test
    fun `an address is read however it is written`() {
        assertEquals(Address("192.168.1.20", 8090), readAddress(" 192.168.1.20 "))
        assertEquals(Address("relay-booth.local", 9000), readAddress("relay-booth.local:9000"))
        assertEquals(Address("10.0.0.5", 8090), readAddress("http://10.0.0.5:8090/signage/lobby"))
        assertEquals("http://[fe80::1]:8091", readAddress("[fe80::1]:8091")?.base)
        for (bad in listOf("", "http://", "two words", "10.0.0.5:port", "10.0.0.5:0", "10.0.0.5:70000", "a..b", "fe80::1", "[x]", "[fe80::1]x", "evil@host", "host?x")) {
            assertNull(bad, readAddress(bad))
        }
    }

    @Test
    fun `a hello says what to show, and nothing else is believed`() {
        assertEquals(Hello.Waiting("K7QPXM"), readHello(200, """{"status":"waiting","code":"K7QPXM"}"""))
        assertEquals(Hello.Paired("Lobby", "/signage/lobby-left"), readHello(200, """{"status":"paired","name":"Lobby","path":"/signage/lobby-left"}"""))
        assertEquals(Hello.Paired("Lobby", null), readHello(200, """{"status":"paired","name":"Lobby","path":null}"""))
        for (path in listOf("//evil.example", "/signage/../admin", "/signage/_/device", "http://x/signage/a")) {
            assertEquals(path, Hello.Paired("", null), readHello(200, JSONObject().put("status", "paired").put("path", path).toString()))
        }
        assertEquals(Hello.Busy, readHello(503, ""))
        assertEquals(Hello.WrongName, readHello(421, "{}"))
        for ((status, body) in listOf(404 to "{}", 200 to "<html>", 200 to "{}", 302 to "")) {
            assertEquals(Hello.NoSignage, readHello(status, body))
        }
        assertEquals("K7Q PXM", spaced("K7QPXM"))
    }

    @Test
    fun `the files a screen plays are found once each`() {
        val (a, b) = "a".repeat(64) to "b".repeat(64)
        val state = """{"items":[{"url":"/signage/_/media/$a.mp4"},{"url":"\/signage\/_\/media\/$b.jpg"},{"url":"/signage/_/media/$a.mp4"},{"url":"https://example.com/x.jpg"}]}"""
        assertEquals(listOf("$a.mp4", "$b.jpg"), mediaIn(state))
        assertEquals(listOf(true, false, false), listOf("$a.mp4", "../$a.mp4", "$a.mp4/..").map(::isMediaName))
    }

    @Test
    fun `a kept state carries on by Relay's clock`() {
        val ahead = clockAhead("""{"server_time":50000}""", 20_000)
        assertEquals(30_000L, ahead)
        val later = JSONObject(stateNow("""{"server_time":50000,"items":[]}""", 30_000, 90_000))
        assertEquals(120_000L, later.getLong("server_time"))
        assertNull(clockAhead("""{"gone":true}""", 0))
    }

    @Test
    fun `a state is new when its content or the clock moved, not when time passed`() {
        val kept = """{"server_time":50000,"items":[1]}"""
        assertEquals(true, sameState(kept, 100, """{"server_time":90000,"items":[1]}""", 1_100))
        assertEquals(false, sameState(kept, 100, """{"server_time":90000,"items":[2]}""", 100))
        assertEquals(false, sameState(kept, 100, """{"server_time":90000,"items":[1]}""", 5_000))
        assertEquals(false, sameState(kept, null, kept, 100))
    }

    @Test
    fun `ranges are read as HTTP means them`() {
        assertEquals(0L..99L, readRange("bytes=0-", 100))
        assertEquals(10L..19L, readRange("bytes=10-19", 100))
        assertEquals(90L..99L, readRange("bytes=90-500", 100))
        assertEquals(95L..99L, readRange("bytes=-5", 100))
        for (none in listOf(null, "", "bytes=100-", "bytes=5-2", "bytes=0-1,4-5", "bytes=x-", "bytes=-0", "lines=1-2")) {
            assertNull(none, readRange(none, 100))
        }
    }

    private fun InputStream.take(n: Int): ByteArray = generateSequence { read().takeIf { it >= 0 } }.take(n).map { it.toByte() }.toList().toByteArray()

    @Test
    fun `part of a file is the same whether or not the reader seeks to it itself`() {
        val bytes = ByteArray(300) { it.toByte() }
        val file = File.createTempFile("part", ".bin").apply { writeBytes(bytes); deleteOnExit() }
        val part = bytes.copyOfRange(100, 200)
        PartOfFile(file, 100L..199L).use { assertArrayEquals(part, it.readBytes()) }
        PartOfFile(file, 100L..199L).use {
            assertEquals("the reader works out the range from the whole size", 300, it.available())
            assertEquals(60, it.skip(60))
            assertEquals(40, it.skip(40))
            assertEquals(100, it.available())
            assertArrayEquals(part, it.readBytes())
        }
        PartOfFile(file, 0L..299L).use {
            assertArrayEquals(bytes.copyOfRange(0, 10), it.take(10))
            assertEquals(290, it.skip(1000))
            assertEquals(-1, it.read())
        }
    }

    @Test
    fun `the longest unused files go first and the ones playing stay`() {
        val kept = listOf(Kept("playing", 50, 1), Kept("old", 30, 2), Kept("recent", 30, 9))
        fun ask(need: Long, free: Long, cap: Long = 1000) = toDelete(kept, setOf("playing"), need, free, keepFree = 10, cap = cap)
        assertEquals(emptyList<String>(), ask(need = 20, free = 100))
        assertEquals(listOf("old"), ask(need = 20, free = 5))
        assertEquals(listOf("old", "recent"), ask(need = 20, free = 100, cap = 80))
        assertNull(ask(need = 200, free = 5))
    }

    @Test
    fun `a PIN is digits`() {
        assertEquals(listOf(true, true, false, false, false), listOf("1234", "12345678", "123", "123456789", "12a4").map(::isPin))
    }
}
