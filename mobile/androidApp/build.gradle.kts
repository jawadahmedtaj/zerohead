plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.compose.compiler)
}

android {
    namespace = "app.zerohead.mobile.android"
    compileSdk {
        version = release(libs.versions.compileSdk.get().toInt()) { minorApiLevel = libs.versions.compileSdkMinor.get().toInt() }
    }

    defaultConfig {
        applicationId = "app.zerohead.mobile"
        minSdk = libs.versions.minSdk.get().toInt()
        targetSdk = libs.versions.targetSdk.get().toInt()
        versionCode = providers.gradleProperty("zerohead.build").get().toInt()
        versionName = providers.gradleProperty("zerohead.version").get()
        // Another service only for a local check: -Pzerohead.connectUrl=http://10.0.2.2:8787
        val service = providers.gradleProperty("zerohead.connectUrl").getOrElse("https://connect.zerohead.app")
        buildConfigField("String", "CONNECT_URL", "\"$service\"")
    }

    buildFeatures { buildConfig = true }

    signingConfigs {
        // The upload key stays outside the repository. Without it a release build is unsigned.
        val file = providers.environmentVariable("ZEROHEAD_ANDROID_KEYSTORE").orNull
        if (file != null) {
            create("upload") {
                storeFile = file(file)
                storePassword = providers.environmentVariable("ZEROHEAD_ANDROID_KEYSTORE_PASSWORD").get()
                keyAlias = providers.environmentVariable("ZEROHEAD_ANDROID_KEY_ALIAS").get()
                keyPassword = providers.environmentVariable("ZEROHEAD_ANDROID_KEY_PASSWORD").get()
            }
        }
    }

    buildTypes {
        debug { applicationIdSuffix = ".debug" }
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
            signingConfig = signingConfigs.findByName("upload")
        }
    }

    lint { warningsAsErrors = false }
}

kotlin { jvmToolchain(21) }

dependencies {
    implementation(projects.shared)
    implementation(libs.activity.compose)
}
