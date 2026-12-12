plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.kotlin.compose)
}

android {
    namespace = "solutions.sultanov.trc"
    compileSdk { version = release(37) { minorApiLevel = 1 } }

    defaultConfig {
        applicationId = "solutions.sultanov.trc"
        minSdk = 26
        targetSdk = 37
        versionCode = 1
        versionName = "0.1.0"
    }

    buildFeatures { compose = true }

    // привязки UniFFI не лежат в репозитории: их создаёт build-core.sh
    sourceSets["main"].kotlin.directories.add("build/generated/uniffi")
}

val buildCore by tasks.registering(Exec::class) {
    commandLine("bash", "${rootDir}/build-core.sh")
    inputs.files(fileTree("${rootDir}/../core") { exclude("target/**") })
    outputs.dir("src/main/jniLibs")
    outputs.dir("build/generated/uniffi")
}
tasks.named("preBuild") { dependsOn(buildCore) }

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
    implementation("${libs.jna.get()}@aar")
}
