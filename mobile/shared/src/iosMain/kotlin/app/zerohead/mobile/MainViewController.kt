package app.zerohead.mobile

import androidx.compose.ui.window.ComposeUIViewController
import app.zerohead.mobile.platform.IosPlatform
import platform.UIKit.UIViewController

private val platform by lazy { IosPlatform() }

/** The app's one screen, for `iosApp`. */
@Suppress("unused", "FunctionName")
fun MainViewController(): UIViewController {
    selfCheckIfAsked()
    return ComposeUIViewController { ZeroheadApp(platform) }
}
