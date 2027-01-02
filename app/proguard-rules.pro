# Add project specific ProGuard rules here.
# By default, the flags in this file are appended to flags specified
# in android-sdk/tools/proguard/proguard-android.txt
# You can edit the include path and order by changing the proguardFiles
# directive in build.gradle.
#
# For more details, see
#   http://developer.android.com/guide/developing/tools/proguard.html

-dontobfuscate
#-renamesourcefileattribute SourceFile
#-keepattributes SourceFile,LineNumberTable

# Temp fix for androidx.window:window:1.0.0-alpha09 imported by termux-shared
# https://issuetracker.google.com/issues/189001730
# https://android-review.googlesource.com/c/platform/frameworks/support/+/1757630
-keep class androidx.window.** { *; }

# JNI bridge: native methods and Rust -> Java callback entry points must keep names
-keep class com.termux.app.agent.AgentNativeBridge { *; }
-keep class com.termux.app.agent.AgentHostBridge { *; }

# Browser AIDL stub and service entry point
-keep class com.termux.app.browser.IBrowserBridge$Stub { *; }
-keep class com.termux.app.browser.BrowserService { *; }
