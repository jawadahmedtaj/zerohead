plugins {
    alias(libs.plugins.kotlin.multiplatform)
    alias(libs.plugins.kotlin.serialization)
    alias(libs.plugins.compose.compiler)
    alias(libs.plugins.compose)
    alias(libs.plugins.android.kmp.library)
}

kotlin {
    jvmToolchain(21)
    compilerOptions {
        allWarningsAsErrors = true
        freeCompilerArgs.add("-Xexpect-actual-classes")
    }

    android {
        namespace = "app.zerohead.mobile.shared"
        compileSdk {
            version = release(libs.versions.compileSdk.get().toInt()) { minorApiLevel = libs.versions.compileSdkMinor.get().toInt() }
        }
        minSdk = libs.versions.minSdk.get().toInt()
        androidResources { enable = true }
    }

    listOf(iosArm64(), iosSimulatorArm64()).forEach { target ->
        target.binaries.framework {
            baseName = "Shared"
            isStatic = true
        }
    }

    // Not an app of its own: it runs the tests, and the check against a real computer, on any machine.
    jvm()

    sourceSets {
        commonMain.dependencies {
            implementation(libs.compose.runtime)
            implementation(libs.compose.foundation)
            implementation(libs.compose.ui)
            implementation(libs.compose.material3)
            implementation(libs.compose.resources)
            implementation(libs.navigation.compose)
            implementation(libs.lifecycle.runtime.compose)
            implementation(libs.lifecycle.viewmodel.compose)
            implementation(libs.coroutines.core)
            implementation(libs.serialization.json)
            implementation(libs.datetime)
            implementation(libs.ktor.core)
            implementation(libs.ktor.websockets)
            implementation(libs.cryptography.core)
            implementation(libs.markdown.m3)
        }
        androidMain.dependencies {
            implementation(libs.androidx.core)
            implementation(libs.ktor.okhttp)
            implementation(libs.cryptography.jdk)
        }
        iosMain.dependencies {
            implementation(libs.ktor.darwin)
            implementation(libs.cryptography.cryptokit)
        }
        jvmMain.dependencies {
            implementation(libs.ktor.okhttp)
            implementation(libs.cryptography.jdk)
        }
        commonTest.dependencies {
            implementation(kotlin("test"))
            implementation(libs.coroutines.test)
            implementation(libs.ktor.mock)
        }
        jvmTest.dependencies {
            implementation(libs.coroutines.swing)
            implementation(libs.compose.ui.test)
        }
    }
}

compose.resources {
    packageOfResClass = "app.zerohead.mobile.resources"
}

tasks.withType<Test>().configureEach {
    // The tests read what the app has to agree with: the vectors, the generated types and the tokens.
    val repo = rootDir.parentFile
    systemProperty("zerohead.repo", repo.path)
    inputs.dir(repo.resolve("connect/protocol/vectors")).withPathSensitivity(PathSensitivity.RELATIVE)
    inputs.dir(repo.resolve("web/src/api/generated")).withPathSensitivity(PathSensitivity.RELATIVE)
    inputs.file(repo.resolve("design/tokens.css")).withPathSensitivity(PathSensitivity.RELATIVE)
    // The first four are set by connect/scripts/interop-mobile.ts, which starts a computer and a service for LiveTest.
    listOf("ZEROHEAD_LIVE_URL", "ZEROHEAD_LIVE_CODE", "ZEROHEAD_LIVE_EMAIL", "ZEROHEAD_LIVE_PASSWORD", "ZEROHEAD_SCREENSHOTS").forEach { name ->
        inputs.property(name, providers.environmentVariable(name).orElse(""))
    }
}
