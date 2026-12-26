package com.relay.signage

import android.annotation.SuppressLint
import android.util.AtomicFile
import java.io.File
import java.io.IOException

/**
 * What a screen needs to play without Relay: its page, the player script, its last state and the uploaded files.
 * Kept in the app's own files, not its cache folder, which Android empties when it wants the space.
 */
class Cache(root: File) {
    private val media = File(root, "media").apply { mkdirs() }
    private val pages = File(root, "pages").apply { mkdirs() }

    class Page(val type: String, val policy: String?, val savedAhead: Long?, val body: ByteArray)

    private fun file(path: String) = AtomicFile(File(pages, path.trim('/').replace(Regex("[^A-Za-z0-9.-]"), "_").take(120)))

    /** The headers that matter are on the first three lines, the body after them. */
    @Synchronized
    fun save(path: String, type: String, policy: String?, body: ByteArray, ahead: Long? = null) {
        val head = listOf(type, policy.orEmpty(), ahead?.toString().orEmpty()).joinToString("") { it.replace('\n', ' ') + "\n" }
        val to = file(path)
        try {
            val out = to.startWrite()
            try {
                out.write(head.toByteArray())
                out.write(body)
                to.finishWrite(out)
            } catch (e: IOException) {
                to.failWrite(out)
            }
        } catch (_: IOException) {
            // A full disk: the screen still plays from Relay.
        }
    }

    @Synchronized
    fun load(path: String): Page? {
        val all = try {
            file(path).readFully()
        } catch (_: IOException) {
            return null
        }
        var at = 0
        val head = List(3) {
            val end = (at..<all.size).firstOrNull { all[it] == '\n'.code.toByte() } ?: return null
            String(all, at, end - at, Charsets.UTF_8).also { at = end + 1 }
        }
        return Page(head[0], head[1].ifEmpty { null }, head[2].toLongOrNull(), all.copyOfRange(at, all.size))
    }

    /** An uploaded file, if it is here. Its date says when it was last played, to the hour. */
    fun media(name: String): File? {
        if (!isMediaName(name)) return null
        val now = System.currentTimeMillis()
        return File(media, name).takeIf { it.isFile }?.also { if (now - it.lastModified() !in 0..HOUR_MS) it.setLastModified(now) }
    }

    /** Fetch the files `wanted` that are not here, in playing order, making room for them. Stops when `stop` says so. */
    fun fetch(base: String, wanted: List<String>, stop: () -> Boolean) {
        media.listFiles { f -> f.name.endsWith(".part") }?.forEach { it.delete() }
        val needed = wanted.toSet()
        for (name in wanted) {
            if (stop()) return
            val to = File(media, name)
            if (to.isFile) continue
            Http.download("$base/signage/_/media/$name", to) { size -> makeRoom(size, needed) }
        }
    }

    @SuppressLint("UsableSpace") // what is really free: other apps' caches are not this one's to push out
    private fun makeRoom(size: Long, wanted: Set<String>): Boolean {
        val kept = media.listFiles()?.filter { isMediaName(it.name) }?.map { Kept(it.name, it.length(), it.lastModified()) }.orEmpty()
        val out = toDelete(kept, wanted, size, media.usableSpace, KEEP_FREE, CAP) ?: return false
        out.forEach { File(media, it).delete() }
        return true
    }

    /** Forget everything: the device goes to another Relay. */
    @Synchronized
    fun clear() {
        media.listFiles()?.forEach { it.delete() }
        pages.listFiles()?.forEach { it.delete() }
    }

    companion object {
        /** A TV with a full disk misbehaves in other ways, so this much is always left. */
        private const val KEEP_FREE = 300L * 1024 * 1024
        private const val HOUR_MS = 3_600_000L
        private const val CAP = 4L * 1024 * 1024 * 1024
    }
}
