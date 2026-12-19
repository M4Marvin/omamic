import org.gradle.api.tasks.Optional
import org.gradle.process.ExecOperations
import java.io.File
import javax.inject.Inject

plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.plugin.compose")
}

val cmakeVersionName = "3.22.1"
val workspaceVersion = providers.fileContents(layout.projectDirectory.file("../../Cargo.toml"))
    .asText.map { toml ->
        Regex("(?m)^version = \"([^\"]+)\"$").find(toml)?.groupValues?.get(1)
            ?: error("workspace version not found in Cargo.toml")
    }
val minimumAndroidApi = providers.environmentVariable("OMAMIC_ANDROID_MIN_API").orElse("23").get().toInt()
val nativeAbis = (groovy.json.JsonSlurper().parseText(providers.environmentVariable("OMAMIC_ANDROID_TARGETS").orElse("""{"arm64-v8a":"aarch64-linux-android","x86_64":"x86_64-linux-android"}""").get()) as Map<*, *>)
    .entries.associate { it.key.toString() to it.value.toString() }
val rustDebugDirectory = layout.buildDirectory.dir("generated/rust/debug")
val rustReleaseDirectory = layout.buildDirectory.dir("generated/rust/release")
val cmakeMakeProgram = providers.environmentVariable("OMAMIC_CMAKE_MAKE_PROGRAM").orNull

android {
    namespace = "audio.omamic"
    compileSdk = 37
    buildToolsVersion = "36.0.0"
    ndkVersion = providers.environmentVariable("OMAMIC_ANDROID_NDK_VERSION").orElse("28.2.13676358").get()

    defaultConfig {
        applicationId = "audio.omamic"
        minSdk = minimumAndroidApi
        targetSdk = 37
        // Play never allows a versionCode to be reused; bump it on every release.
        versionCode = 7
        versionName = workspaceVersion.get()


        ndk { abiFilters += nativeAbis.keys }
        externalNativeBuild {
            cmake {
                arguments += "-DANDROID_STL=c++_shared"
                if (!cmakeMakeProgram.isNullOrBlank()) {
                    arguments += "-DCMAKE_MAKE_PROGRAM=$cmakeMakeProgram"
                }
            }
        }
    }

    buildFeatures {
        buildConfig = true
        compose = true
        prefab = true
    }
    androidResources {
        generateLocaleConfig = true
        localeFilters += listOf("en", "es")
    }
    flavorDimensions += "store"
    productFlavors {
        create("foss") { dimension = "store" }

        create("play") {
            dimension = "store"
            minSdk = maxOf(minimumAndroidApi, 24)
        }
    }
    testOptions { unitTests.isIncludeAndroidResources = true }
    buildTypes {
        debug {
            externalNativeBuild {
                cmake {
                    arguments += "-DOMAMIC_RUST_LIB_DIR=${rustDebugDirectory.get().asFile.absolutePath}"
                }
            }
        }
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
            ndk { debugSymbolLevel = "SYMBOL_TABLE" }
            externalNativeBuild {
                cmake {
                    arguments += "-DOMAMIC_RUST_LIB_DIR=${rustReleaseDirectory.get().asFile.absolutePath}"
                }
            }
        }
    }
    externalNativeBuild {
        cmake {
            path = file("../../crates/phone/src/android/CMakeLists.txt")
            version = cmakeVersionName
        }
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    packaging { jniLibs { useLegacyPackaging = false } }
    dependenciesInfo { includeInApk = false }
}

dependencies {
    implementation(platform("androidx.compose:compose-bom:2026.09.00"))
    implementation("androidx.compose.ui:ui")
    implementation("androidx.compose.foundation:foundation")
    implementation("androidx.compose.animation:animation-core")
    implementation("androidx.compose.material3:material3")
    implementation("androidx.activity:activity-compose:1.12.4")
    implementation("androidx.annotation:annotation:1.9.1")
    implementation("androidx.datastore:datastore-preferences:1.2.1")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.9.0")
    implementation("com.google.oboe:oboe:1.11.0")
    implementation("net.java.dev.jna:jna:5.19.1@aar")
    testImplementation("junit:junit:4.13.2")
    testImplementation("androidx.test:core:1.5.0")
    testImplementation("androidx.annotation:annotation-experimental:1.4.1")
    testImplementation("androidx.lifecycle:lifecycle-common:2.10.0")
    testImplementation("net.java.dev.jna:jna:5.19.1")
    testImplementation("org.robolectric:robolectric:4.16.1")
    testImplementation("org.jetbrains.kotlinx:kotlinx-coroutines-test:1.9.0")
}

dependencyLocking { lockAllConfigurations() }

abstract class BuildRust : DefaultTask() {
    @get:OutputDirectory abstract val outputDirectory: DirectoryProperty
    @get:InputFiles @get:PathSensitive(PathSensitivity.RELATIVE)
    abstract val rustInputs: ConfigurableFileCollection
    @get:Internal abstract val repository: DirectoryProperty
    @get:Internal abstract val sdkDirectory: DirectoryProperty
    @get:Internal abstract val ndkDirectory: DirectoryProperty
    @get:Internal abstract val cargoHome: Property<String>
    @get:LocalState abstract val targetDirectory: DirectoryProperty
    @get:Input abstract val minimumApi: Property<Int>
    @get:Input abstract val abis: MapProperty<String, String>
    @get:Input abstract val toolEnvironment: MapProperty<String, String>
    @get:InputFiles @get:PathSensitive(PathSensitivity.NONE)
    abstract val toolchainMetadata: ConfigurableFileCollection
    @get:Input abstract val cmakeVersion: Property<String>
    @get:Input @get:Optional abstract val cmakeMakeProgram: Property<String>
    @get:Input abstract val releaseBuild: Property<Boolean>
    @get:Inject abstract val exec: ExecOperations

    @TaskAction fun build() {
        val target = targetDirectory.get().asFile
        val windows = System.getProperty("os.name").lowercase().contains("windows")
        val exe = if (windows) ".exe" else ""




        val sdkCmakeBin = sdkDirectory.get().asFile.resolve("cmake/${cmakeVersion.get()}/bin")
        val ninjaBin = cmakeMakeProgram.orNull?.let { File(it).parentFile }
        val sdkCmake = sdkCmakeBin.resolve("cmake$exe")




        val prefixes = listOf(repository.get().asFile.absolutePath to ".", cargoHome.get() to "/cargo")
        val rustFlags = prefixes.joinToString(", ") { (from, to) ->
            "'--remap-path-prefix=$from=$to'"
        }
        val cFlags = prefixes.joinToString(" ") { (from, to) -> "-ffile-prefix-map=$from=$to" }
        abis.get().forEach { (abi, triple) ->
            val arguments = mutableListOf("cargo", "ndk", "-t", abi,
                "-P", minimumApi.get().toString(), "build", "--locked", "-p", "omamic-phone",
                "--target-dir", target.absolutePath, "--config", "target.$triple.rustflags = [$rustFlags]")
            if (releaseBuild.get()) arguments += "--release"
            exec.exec {
                workingDir(repository.get().asFile)
                commandLine(arguments)
                environment("ANDROID_NDK_HOME", ndkDirectory.get().asFile.absolutePath)
                environment("ANDROID_NDK_ROOT", ndkDirectory.get().asFile.absolutePath)
                environment(toolEnvironment.get())
                environment("PKG_CONFIG_ALLOW_CROSS", "0")
                environment("CFLAGS_${triple.replace('-', '_')}", cFlags)
                environment("CXXFLAGS_${triple.replace('-', '_')}", cFlags)
                if (sdkCmake.isFile) {
                    environment("CMAKE", sdkCmake.absolutePath)
                }
                val toolBin = ninjaBin ?: sdkCmakeBin
                if (toolBin.isDirectory) {
                    environment("PATH", "${toolBin.absolutePath}${File.pathSeparator}${toolEnvironment.get().getValue("PATH")}")
                }
                environment("CMAKE_GENERATOR", "Ninja")
            }
        }

        val output = outputDirectory.get().asFile
        val profile = if (releaseBuild.get()) "release" else "debug"
        abis.get()
            .forEach { (abi, triple) ->
                val source = target.resolve(triple).resolve(profile).resolve("libomamic_phone.a")
                check(source.isFile) { "cargo did not produce $source" }
                val destination = output.resolve(abi).resolve("libomamic_phone.a")
                destination.parentFile.mkdirs()
                source.copyTo(destination, overwrite = true)
            }
    }
}

fun registerRustTask(name: String, release: Boolean) = tasks.register<BuildRust>(name) {
    outputDirectory.set(layout.buildDirectory.dir("generated/rust/${if (release) "release" else "debug"}"))
    repository.set(rootProject.layout.projectDirectory.dir(".."))
    sdkDirectory.set(androidComponents.sdkComponents.sdkDirectory)
    ndkDirectory.set(androidComponents.sdkComponents.ndkDirectory)
    cargoHome.set(providers.environmentVariable("CARGO_HOME")
        .orElse(providers.systemProperty("user.home").map { File(it, ".cargo").path }))
    targetDirectory.set(layout.buildDirectory.dir("rust-target"))
    cmakeVersion.set(cmakeVersionName)
    minimumApi.set(minimumAndroidApi)
    abis.set(nativeAbis)
    toolEnvironment.set(providers.provider {
        val names = listOf("RUSTUP_TOOLCHAIN", "RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS", "CC", "CXX", "CFLAGS", "CXXFLAGS", "LDFLAGS", "NIX_CFLAGS_COMPILE", "NIX_LDFLAGS")
        buildMap {
            providers.environmentVariable("PATH").orElse(providers.environmentVariable("Path")).orNull
                ?.let { put("PATH", it) }
            names.forEach { name ->
                providers.environmentVariable(name).orNull?.let { put(name, it) }
            }
        }
    })
    toolchainMetadata.from(androidComponents.sdkComponents.ndkDirectory.map { it.file("source.properties") },
        androidComponents.sdkComponents.sdkDirectory.map { it.file("cmake/$cmakeVersionName/source.properties") })
    cmakeMakeProgram.set(providers.environmentVariable("OMAMIC_CMAKE_MAKE_PROGRAM"))
    releaseBuild.set(release)
    rustInputs.from(fileTree("../../crates/phone"), fileTree("../../crates/core"), fileTree("../../crates/state"),
        file("../../Cargo.toml"), file("../../Cargo.lock"), file("../../rust-toolchain.toml"), fileTree("../../.cargo"))
}

val rustDebug = registerRustTask("buildRustDebug", false)
val rustRelease = registerRustTask("buildRustRelease", true)

fun hostEnvironment() = providers.provider {
    buildMap {
        providers.environmentVariable("PATH").orElse(providers.environmentVariable("Path")).orNull
            ?.let { put("PATH", it) }
        providers.environmentVariable("RUSTUP_TOOLCHAIN").orNull?.let { put("RUSTUP_TOOLCHAIN", it) }
    }
}

abstract class GenerateBindings : DefaultTask() {
    @get:InputFiles @get:PathSensitive(PathSensitivity.NONE)
    abstract val library: ConfigurableFileCollection
    @get:InputFiles @get:PathSensitive(PathSensitivity.RELATIVE)
    abstract val generatorInputs: ConfigurableFileCollection
    @get:OutputDirectory abstract val outputDirectory: DirectoryProperty
    @get:Internal abstract val repository: DirectoryProperty
    @get:LocalState abstract val targetDirectory: DirectoryProperty
    @get:Input abstract val toolEnvironment: MapProperty<String, String>
    @get:Inject abstract val exec: ExecOperations
    @get:Inject abstract val files: FileSystemOperations

    @TaskAction fun generate() {
        val output = outputDirectory.get().asFile
        files.delete { delete(output) }
        exec.exec {
            workingDir(repository.get().asFile)
            commandLine("cargo", "run", "--locked", "-p", "uniffi-bindgen",
                "--target-dir", targetDirectory.get().asFile.absolutePath, "--",
                "generate", "--library", library.singleFile.absolutePath,
                "--language", "kotlin", "--no-format", "--out-dir", output.absolutePath)
            environment(toolEnvironment.get())
        }
    }
}



fun registerBindingsTask(name: String, rustTask: TaskProvider<BuildRust>) =
    tasks.register<GenerateBindings>(name) {
        library.from(rustTask.flatMap { it.outputDirectory.file("${nativeAbis.keys.first()}/libomamic_phone.a") })
        generatorInputs.from(file("../../crates/phone/uniffi.toml"), fileTree("../../crates/uniffi-bindgen"))
        outputDirectory.set(layout.buildDirectory.dir("generated/uniffi/${rustTask.name}"))
        repository.set(rootProject.layout.projectDirectory.dir(".."))
        targetDirectory.set(layout.buildDirectory.dir("rust-host-target"))
        toolEnvironment.set(hostEnvironment())
    }

val bindingsDebug = registerBindingsTask("generateBindingsDebug", rustDebug)
val bindingsRelease = registerBindingsTask("generateBindingsRelease", rustRelease)

abstract class BuildHostLibrary : DefaultTask() {
    @get:InputFiles @get:PathSensitive(PathSensitivity.RELATIVE)
    abstract val rustInputs: ConfigurableFileCollection
    @get:Internal abstract val repository: DirectoryProperty
    @get:OutputDirectory abstract val targetDirectory: DirectoryProperty
    @get:Input abstract val toolEnvironment: MapProperty<String, String>
    @get:Inject abstract val exec: ExecOperations

    @TaskAction fun build() {
        exec.exec {
            workingDir(repository.get().asFile)
            commandLine("cargo", "rustc", "--locked", "-p", "omamic-phone", "--lib",
                "--crate-type", "cdylib", "--target-dir", targetDirectory.get().asFile.absolutePath)
            environment(toolEnvironment.get())
        }
    }
}


val hostLibrary = tasks.register<BuildHostLibrary>("buildHostLibrary") {
    rustInputs.from(fileTree("../../crates/phone"), fileTree("../../crates/core"), fileTree("../../crates/state"),
        file("../../Cargo.toml"), file("../../Cargo.lock"), file("../../rust-toolchain.toml"))
    repository.set(rootProject.layout.projectDirectory.dir(".."))
    targetDirectory.set(layout.buildDirectory.dir("rust-host-library"))
    toolEnvironment.set(providers.provider {
        buildMap {
            putAll(hostEnvironment().get())
            listOf("CC", "CXX", "CFLAGS", "CXXFLAGS", "LDFLAGS", "NIX_CFLAGS_COMPILE", "NIX_LDFLAGS")
                .forEach { name -> providers.environmentVariable(name).orNull?.let { put(name, it) } }
        }
    })
}
tasks.withType<Test>().configureEach {
    dependsOn(hostLibrary)
    systemProperty("jna.library.path",
        layout.buildDirectory.dir("rust-host-library/debug").get().asFile.absolutePath)


    systemProperty("robolectric.dependency.repo.id", "google-maven-central")
    systemProperty("robolectric.dependency.repo.url", "https://maven-central.storage-download.googleapis.com/maven2")
}

abstract class CopyNativeNotices : DefaultTask() {
    @get:InputFile abstract val projectLicense: RegularFileProperty
    @get:InputFile abstract val licenseException: RegularFileProperty
    @get:InputFile abstract val thirdPartyNotices: RegularFileProperty
    @get:InputFile abstract val thirdPartyLicenses: RegularFileProperty
    @get:OutputDirectory abstract val outputDirectory: DirectoryProperty
    @get:Inject abstract val files: FileSystemOperations
    @TaskAction fun copy() {
        files.sync {
            from(projectLicense) { rename { "OMAMIC-LICENSE" } }
            from(licenseException) { rename { "OMAMIC-LICENSE-EXCEPTION" } }
            from(thirdPartyNotices)
            from(thirdPartyLicenses) { rename { "THIRD_PARTY_LICENSES" } }
            into(outputDirectory.dir("licenses"))
        }
    }
}
val nativeNotices = tasks.register<CopyNativeNotices>("copyNativeNotices") {
    projectLicense.set(rootProject.file("../LICENSE"))
    licenseException.set(rootProject.file("../LICENSE-EXCEPTION"))
    thirdPartyNotices.set(rootProject.file("../THIRD_PARTY_NOTICES"))
    thirdPartyLicenses.set(rootProject.file("../licenses/android.txt"))
    outputDirectory.set(layout.buildDirectory.dir("generated/native-notices"))
}

androidComponents.onVariants { variant ->
    variant.sources.assets?.addGeneratedSourceDirectory(nativeNotices, CopyNativeNotices::outputDirectory)
    variant.sources.kotlin?.addGeneratedSourceDirectory(
        if (variant.buildType == "release") bindingsRelease else bindingsDebug,
        GenerateBindings::outputDirectory)
}




listOf("Debug" to rustDebug, "RelWithDebInfo" to rustRelease, "Release" to rustRelease)
    .forEach { (profile, rustTask) ->
        tasks.matching {
            it.name.startsWith("configureCMake$profile") || it.name.startsWith("buildCMake$profile")
        }.configureEach {
            dependsOn(rustTask)
            inputs.dir(rustTask.flatMap { it.outputDirectory })
        }
    }
