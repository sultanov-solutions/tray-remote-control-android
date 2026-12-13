plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.kotlin.compose)
}

// версия приложения и ядра: одно место, gradle.properties (trcVersion); versionCode - см. docs/release.md
val trcVersion = providers.gradleProperty("trcVersion").get()
val abiCodes = mapOf("armeabi-v7a" to 1, "arm64-v8a" to 2, "x86_64" to 3)
val (major, minor, patch) = trcVersion.split(".").map { it.toInt() }
val baseCode = (major * 10000 + minor * 100 + patch) * 10

// сборка "beta" (ночная): коммит и число коммитов - из окружения (CI, docker/build.sh) или из git; versionCode beta = число коммитов * 10 + abi
fun git(vararg a: String) = runCatching { ProcessBuilder("git", *a).directory(rootDir).start().inputStream.bufferedReader().readText().trim() }.getOrNull()?.takeIf { it.isNotEmpty() }
val commit = System.getenv("TRC_COMMIT") ?: git("rev-parse", "HEAD") ?: "unknown"
val commitCount = (System.getenv("TRC_COMMIT_COUNT") ?: git("rev-list", "--count", "HEAD"))?.toIntOrNull() ?: 1

// подпись выпуска: ключ из переменных окружения; без них релизная сборка получается неподписанной (*-release-unsigned.apk)
val signingEnv = listOf("TRC_KEYSTORE_FILE", "TRC_KEYSTORE_PASSWORD", "TRC_KEY_ALIAS", "TRC_KEY_PASSWORD").associateWith { System.getenv(it) }
val canSign = signingEnv.values.all { !it.isNullOrEmpty() }

android {
    namespace = "solutions.sultanov.trc"
    compileSdk { version = release(37) { minorApiLevel = 1 } }

    defaultConfig {
        applicationId = "solutions.sultanov.trc"
        minSdk = 26
        targetSdk = 37
        versionCode = baseCode
        versionName = trcVersion
        buildConfigField("String", "COMMIT", "\"$commit\"")
    }

    // stable - выпуски (TRC), beta - ночные сборки main (TRC β) рядом с ним: другой applicationId, значок и подпись того же ключа
    flavorDimensions += "channel"
    productFlavors {
        create("stable") {
            dimension = "channel"
            buildConfigField("String", "CHANNEL", "\"release\"")
        }
        create("beta") {
            dimension = "channel"
            applicationIdSuffix = ".beta"
            versionNameSuffix = "-beta+${commit.take(7)}"
            buildConfigField("String", "CHANNEL", "\"nightly\"")
        }
    }

    signingConfigs {
        if (canSign) create("release") {
            storeFile = file(signingEnv.getValue("TRC_KEYSTORE_FILE")!!)
            storePassword = signingEnv["TRC_KEYSTORE_PASSWORD"]
            keyAlias = signingEnv["TRC_KEY_ALIAS"]
            keyPassword = signingEnv["TRC_KEY_PASSWORD"]
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
            if (canSign) signingConfig = signingConfigs.getByName("release")
        }
    }

    // по APK на ABI и универсальный; только для релизных задач, чтобы отладочный app-debug.apk остался одним файлом
    splits {
        abi {
            // -PtrcSplit: отладочная сборка тоже по процессорам (APK для телефона меньше в разы)
            isEnable = gradle.startParameter.taskNames.any { it.contains("Release", ignoreCase = true) } || project.hasProperty("trcSplit")
            reset()
            include(*abiCodes.keys.toTypedArray())
            isUniversalApk = true
        }
    }

    buildFeatures {
        compose = true
        buildConfig = true
    }

    // привязки UniFFI не лежат в репозитории: их создаёт build-core.sh
    sourceSets["main"].kotlin.directories.add("build/generated/uniffi")
    sourceSets["main"].assets.directories.add("build/generated/assets")
}

androidComponents.onVariants { variant ->
    variant.outputs.forEach { out ->
        val abi = out.filters.firstOrNull { it.filterType == com.android.build.api.variant.FilterConfiguration.FilterType.ABI }?.identifier
        out.versionCode.set((if (variant.flavorName == "beta") commitCount * 10 else baseCode) + (abiCodes[abi] ?: 0))
    }
}

// версия ядра в Cargo.toml должна совпадать с trcVersion
val checkCoreVersion by tasks.registering {
    val cargo = file("${rootDir}/../core/Cargo.toml")
    inputs.file(cargo)
    doLast {
        val v = Regex("""(?m)^version = "([^"]+)"""").find(cargo.readText())?.groupValues?.get(1)
        check(v == trcVersion) { "core/Cargo.toml has version $v, gradle.properties trcVersion is $trcVersion" }
    }
}

// текст лицензий для экрана «Лицензии»: THIRD_PARTY.md из корня репозитория
val copyLicenses by tasks.registering(Copy::class) {
    from("${rootDir}/../THIRD_PARTY.md")
    into(layout.buildDirectory.dir("generated/assets"))
}

val buildCore by tasks.registering(Exec::class) {
    commandLine("bash", "${rootDir}/build-core.sh")
    inputs.files(fileTree("${rootDir}/../core") { exclude("target/**") })
    outputs.dir("src/main/jniLibs")
    outputs.dir("build/generated/uniffi")
}
tasks.named("preBuild") { dependsOn(buildCore, checkCoreVersion, copyLicenses) }

dependencies {
    implementation(platform(libs.androidx.compose.bom))
    implementation(libs.androidx.compose.ui)
    implementation(libs.androidx.compose.material3)
    implementation(libs.androidx.activity.compose)
    implementation(libs.androidx.navigation.compose)
    implementation(libs.androidx.lifecycle.viewmodel.compose)
    implementation(libs.androidx.compose.material.icons.core)
    implementation(libs.androidx.camera.camera2)
    implementation(libs.androidx.camera.lifecycle)
    implementation(libs.androidx.camera.view)
    implementation(libs.androidx.biometric)
    implementation(libs.zxing.core)
    implementation(libs.termux.terminal.view)
    testImplementation(libs.junit)
    // в JVM-тестах org.json из android.jar - заглушка
    testImplementation("org.json:json:20240303")
    implementation("${libs.jna.get()}@aar")
}
