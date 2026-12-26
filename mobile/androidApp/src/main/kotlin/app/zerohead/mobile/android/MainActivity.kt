package app.zerohead.mobile.android

import android.app.Application
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import app.zerohead.mobile.ZeroheadApp
import app.zerohead.mobile.platform.AndroidPlatform

class ZeroheadApplication : Application() {
    /** One for the process, so the activity can be made again without another connection's key or store. */
    val platform by lazy { AndroidPlatform(this, BuildConfig.CONNECT_URL, BuildConfig.VERSION_NAME) }
}

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        setContent { ZeroheadApp((application as ZeroheadApplication).platform) }
    }
}
