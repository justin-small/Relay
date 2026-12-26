import java.util.Properties

plugins {
    id("com.android.application")
}

// The upload key stays out of git: see "Release builds" in README.md.
val signing = Properties().apply {
    rootProject.file("keystore.properties").takeIf { it.exists() }?.inputStream()?.use { load(it) }
}

android {
    namespace = "com.relay.signage"
    compileSdk = 36

    defaultConfig {
        applicationId = "com.relay.signage"
        minSdk = 26
        targetSdk = 36
        versionCode = 1
        versionName = "1.0.0"
    }

    signingConfigs {
        if (signing.isNotEmpty()) {
            create("release") {
                storeFile = rootProject.file(signing.getProperty("storeFile"))
                storePassword = signing.getProperty("storePassword")
                keyAlias = signing.getProperty("keyAlias")
                keyPassword = signing.getProperty("keyPassword")
            }
        }
    }

    buildTypes {
        release {
            signingConfig = signingConfigs.findByName("release")
        }
    }

    buildFeatures {
        buildConfig = true
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    lint {
        warningsAsErrors = true
        // Newer versions of the build tools are taken on purpose, not when lint notices one.
        disable += setOf("AndroidGradlePluginVersion", "GradleDependency", "NewerVersionAvailable", "OldTargetApi")
    }
}

dependencies {
    testImplementation("junit:junit:4.13.2")
    testImplementation("org.json:json:20250517")
}

/** The demo plays with Relay's own player script, copied from the signage module so there is only one. */
abstract class CopyPlayer : DefaultTask() {
    @get:InputFile
    abstract val script: RegularFileProperty

    @get:OutputDirectory
    abstract val into: DirectoryProperty

    @TaskAction
    fun copy() {
        val out = into.get().file("demo/player.js").asFile
        out.parentFile.mkdirs()
        script.get().asFile.copyTo(out, overwrite = true)
    }
}

val copyPlayer = tasks.register<CopyPlayer>("copyPlayer") {
    script.set(rootProject.file("../../app/modules/signage/static/player.js"))
}

androidComponents.onVariants { variant ->
    variant.sources.assets?.addGeneratedSourceDirectory(copyPlayer, CopyPlayer::into)
}
