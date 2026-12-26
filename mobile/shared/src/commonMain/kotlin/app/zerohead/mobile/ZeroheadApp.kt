package app.zerohead.mobile

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.key
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import app.zerohead.mobile.data.Account
import app.zerohead.mobile.data.Stage
import app.zerohead.mobile.platform.Platform
import app.zerohead.mobile.ui.ComputersScreen
import app.zerohead.mobile.ui.Loading
import app.zerohead.mobile.ui.OutlineButton
import app.zerohead.mobile.ui.Shell
import app.zerohead.mobile.ui.SignInScreen
import app.zerohead.mobile.ui.Trouble
import app.zerohead.mobile.ui.ZeroheadTheme
import app.zerohead.mobile.ui.Zh
import kotlinx.coroutines.launch

/** The whole app. Each phone's own project only makes its [Platform] and shows this. */
@Composable
fun ZeroheadApp(platform: Platform) {
    val scope = rememberCoroutineScope()
    val account = remember(platform) { Account(platform, scope) }
    LaunchedEffect(account) { account.start() }
    ZeroheadTheme {
        Box(Modifier.fillMaxSize().background(Zh.colors.page).windowInsetsPadding(WindowInsets.safeDrawing)) {
            when (val stage = account.stage) {
                Stage.Starting -> Loading()
                is Stage.Failed -> Column(Modifier.padding(24.dp)) {
                    Trouble(stage.message, Modifier.padding(bottom = 16.dp))
                    OutlineButton("Try again") { scope.launch { account.start() } }
                }
                Stage.SignedOut -> SignInScreen(account)
                is Stage.Computers -> ComputersScreen(account, stage)
                // Another computer is another shell: nothing of the one before stays.
                is Stage.Open -> key(stage.api) { Shell(account, stage, platform.appVersion) }
            }
        }
    }
}
