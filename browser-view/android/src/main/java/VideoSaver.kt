package dev.leanbrowser.browserview

import android.annotation.TargetApi
import android.content.ContentValues
import android.content.Context
import android.media.MediaCodec
import android.media.MediaExtractor
import android.media.MediaFormat
import android.media.MediaMuxer
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.provider.MediaStore
import java.io.File
import java.nio.ByteBuffer

/** Puts downloaded videos in the gallery, in "Movies/LeanBrowser". */
object VideoSaver {
    private const val FOLDER = "LeanBrowser"
    private const val FIRST_BUFFER = 1024 * 1024

    fun save(context: Context, video: File, audio: File?, name: String): Uri {
        var file = video
        // Few apps open a transport stream, and the sound may be apart.
        if (audio != null || video.extension == "ts") {
            file = File(video.parentFile, "joined.mp4")
            join(listOfNotNull(video, audio), file)
        }
        return if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            toGallery(context, file, name)
        } else {
            // Without asking for a permission, older versions only let the app use its own folder.
            val folder = context.getExternalFilesDir(Environment.DIRECTORY_MOVIES) ?: context.filesDir
            val names = generateSequence(1) { it + 1 }.map { if (it == 1) name else "$name $it" }
            val target = names.map { File(folder, "$it.${file.extension}") }.first { !it.exists() }
            Uri.fromFile(file.copyTo(target))
        }
    }

    @TargetApi(Build.VERSION_CODES.Q)
    private fun toGallery(context: Context, file: File, name: String): Uri {
        val type = when (file.extension) {
            "webm" -> "video/webm"
            "mov" -> "video/quicktime"
            else -> "video/mp4"
        }
        val values = ContentValues().apply {
            put(MediaStore.Video.Media.DISPLAY_NAME, "$name.${file.extension}")
            put(MediaStore.Video.Media.MIME_TYPE, type)
            put(MediaStore.Video.Media.RELATIVE_PATH, "${Environment.DIRECTORY_MOVIES}/$FOLDER")
            put(MediaStore.Video.Media.IS_PENDING, 1)
        }
        val resolver = context.contentResolver
        val place = checkNotNull(resolver.insert(MediaStore.Video.Media.EXTERNAL_CONTENT_URI, values)) {
            "the gallery does not take it"
        }
        try {
            checkNotNull(resolver.openOutputStream(place)).use { out -> file.inputStream().use { it.copyTo(out) } }
            resolver.update(place, ContentValues().apply { put(MediaStore.Video.Media.IS_PENDING, 0) }, null, null)
        } catch (e: Exception) {
            resolver.delete(place, null, null)
            throw e
        }
        return place
    }

    /** Makes one MP4 file of the pictures and sounds in these files, without changing them. */
    private fun join(files: List<File>, target: File) {
        val muxer = MediaMuxer(target.path, MediaMuxer.OutputFormat.MUXER_OUTPUT_MPEG_4)
        val sources = files.map { file -> MediaExtractor().apply { setDataSource(file.path) } }
        try {
            // For each file, which of its tracks goes where.
            val tracks = sources.map { source ->
                (0 until source.trackCount).mapNotNull { track ->
                    val format = source.getTrackFormat(track)
                    val mime = format.getString(MediaFormat.KEY_MIME).orEmpty()
                    if (!mime.startsWith("video/") && !mime.startsWith("audio/")) return@mapNotNull null
                    source.selectTrack(track)
                    track to muxer.addTrack(format)
                }.toMap()
            }
            check(tracks.any { it.isNotEmpty() }) { "there is no video in the file" }
            muxer.start()
            var buffer = ByteBuffer.allocate(FIRST_BUFFER)
            val info = MediaCodec.BufferInfo()
            for ((source, places) in sources.zip(tracks)) {
                // Streams rarely start at zero, and the picture and sound of one file start together.
                val start = source.sampleTime
                while (source.sampleTime >= 0) {
                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P && source.sampleSize > buffer.capacity()) {
                        buffer = ByteBuffer.allocate(source.sampleSize.toInt())
                    }
                    val size = source.readSampleData(buffer, 0)
                    val key = source.sampleFlags and MediaExtractor.SAMPLE_FLAG_SYNC != 0
                    val time = (source.sampleTime - start).coerceAtLeast(0)
                    info.set(0, size, time, if (key) MediaCodec.BUFFER_FLAG_KEY_FRAME else 0)
                    muxer.writeSampleData(places.getValue(source.sampleTrackIndex), buffer, info)
                    source.advance()
                }
            }
            muxer.stop()
        } finally {
            sources.forEach { it.release() }
            muxer.release()
        }
    }
}
