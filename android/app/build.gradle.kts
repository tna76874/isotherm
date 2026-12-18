// The native library (libisotherm.so) is built by cargo-ndk into
// src/main/jniLibs before Gradle runs: see `make android` or the CI workflow.

plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

// Version from the release tag (v1.2.3), else from the environment, else dev.
val versionTag: String = System.getenv("ISOTHERM_VERSION") ?: "0.1.0"
val versionParts = versionTag.removePrefix("v").split(".", "-").mapNotNull { it.toIntOrNull() } + listOf(0, 0, 0)
val computedVersionCode = versionParts[0] * 10000 + versionParts[1] * 100 + versionParts[2]

android {
    namespace = "io.github.tna76874.isotherm"
    compileSdk = 35

    defaultConfig {
        applicationId = "io.github.tna76874.isotherm"
        minSdk = 26
        targetSdk = 35
        versionCode = maxOf(1, computedVersionCode)
        versionName = versionTag.removePrefix("v")
    }

    signingConfigs {
        create("release") {
            val store = System.getenv("ISOTHERM_KEYSTORE")
            if (store != null) {
                storeFile = file(store)
                storePassword = System.getenv("ISOTHERM_KEYSTORE_PASSWORD")
                keyAlias = System.getenv("ISOTHERM_KEY_ALIAS")
                keyPassword = System.getenv("ISOTHERM_KEY_PASSWORD") ?: System.getenv("ISOTHERM_KEYSTORE_PASSWORD")
            }
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = false
            signingConfig = if (System.getenv("ISOTHERM_KEYSTORE") != null) {
                signingConfigs.getByName("release")
            } else {
                // Local builds without the release key: installable, but not updatable from releases.
                signingConfigs.getByName("debug")
            }
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    kotlinOptions {
        jvmTarget = "17"
    }
    packaging {
        jniLibs.useLegacyPackaging = false
    }
}

dependencies {
    implementation("androidx.core:core-ktx:1.13.1")
}
