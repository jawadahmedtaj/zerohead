package app.zerohead.mobile.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.autofill.ContentType
import androidx.compose.ui.semantics.contentType
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import app.zerohead.mobile.connect.ConnectComputer
import app.zerohead.mobile.data.Account
import app.zerohead.mobile.data.Stage
import app.zerohead.mobile.data.accountWords

/** The first screen: a code from the computer, or an account that is there already. */
@Composable
fun SignInScreen(account: Account) {
    var withAccount by rememberSaveable { mutableStateOf(false) }
    val work = rememberWork { it.accountWords() }
    Column(
        Modifier.fillMaxSize().imePadding().verticalScroll(rememberScrollState()).padding(Sides),
        verticalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        Spacer(Modifier.height(40.dp))
        Text(if (withAccount) "Sign in." else "Reach your computer.", Modifier.semantics { heading() }, style = Zh.type.title)
        if (withAccount) {
            var email by rememberSaveable { mutableStateOf("") }
            // Not saved: a password is never written to the phone's storage.
            val password = remember { TextFieldState() }
            val ready = email.isNotBlank() && password.text.isNotEmpty() && !work.busy
            fun go() {
                if (ready) work.run { account.signIn(email, password.text.toString()) }
            }
            Note("Use the account your computer is linked to.")
            TextBox(
                email, { email = it }, "Email", Modifier.semantics { contentType = ContentType.EmailAddress }, !work.busy,
                options = KeyboardOptions(autoCorrectEnabled = false, keyboardType = KeyboardType.Email, imeAction = ImeAction.Next),
            )
            PasswordBox(password, "Password", Modifier.semantics { contentType = ContentType.Password }, !work.busy, ::go)
            Trouble(work.error)
            MainButton("Sign in", Modifier.fillMaxWidth(), ready, ::go)
        } else {
            var code by rememberSaveable { mutableStateOf("") }
            val ready = code.count(Char::isLetterOrDigit) == 10 && !work.busy
            fun go() {
                if (ready) work.run { account.pair(code) }
            }
            Note("On your computer, open zerohead, go to Settings, then Devices & remote, and press Pair a device. Type the code it shows here.")
            TextBox(
                code, { code = it.uppercase().take(16) }, "Code from your computer", Modifier.semantics { contentType = ContentType.SmsOtpCode }, !work.busy,
                options = KeyboardOptions(KeyboardCapitalization.Characters, autoCorrectEnabled = false, KeyboardType.Ascii, ImeAction.Go),
                actions = KeyboardActions(onGo = { go() }),
            )
            Trouble(work.error)
            MainButton(if (work.busy) "Pairing" else "Pair this phone", Modifier.fillMaxWidth(), ready, ::go)
        }
        PlainButton(if (withAccount) "Use a code from the computer" else "Sign in with an account", Modifier.fillMaxWidth(), !work.busy) {
            withAccount = !withAccount
            work.error = null
        }
    }
}

/** The computers of an account. */
@Composable
fun ComputersScreen(account: Account, stage: Stage.Computers) {
    var computers by remember(stage) { mutableStateOf<List<ConnectComputer>?>(null) }
    var forgetting by remember { mutableStateOf(false) }
    val work = rememberWork { it.accountWords() }
    fun load() = work.run { computers = account.computers(stage.signIn) }
    LaunchedEffect(stage) { load() }
    LazyColumn(Modifier.fillMaxSize().padding(horizontal = Sides)) {
        item {
            Text("Your computers.", Modifier.padding(top = 56.dp, bottom = 8.dp).semantics { heading() }, style = Zh.type.title)
            Note(stage.signIn.email.orEmpty())
            Trouble(work.error, Modifier.padding(vertical = 12.dp))
            if (work.busy && computers == null) Loading()
        }
        items(computers.orEmpty(), { it.id }) { computer ->
            ListRow(
                title = computer.name,
                note = if (computer.online) "Online" else "Offline" + (computer.lastSeenAt?.let { ", last seen ${whenWords(it)}" } ?: ""),
                onClick = { work.run { account.open(stage.signIn, computer) } },
            )
        }
        item {
            if (computers?.isEmpty() == true) {
                Note("No computer is linked to this account yet. On your computer, open zerohead, go to Settings, then Devices & remote.", Modifier.padding(vertical = 12.dp))
            }
            PlainButton("Look again", Modifier.padding(top = 12.dp), !work.busy, ::load)
            PlainButton("Sign out", enabled = !work.busy) { forgetting = true }
        }
    }
    if (forgetting) ForgetQuestion(account, paired = false) { forgetting = false }
}

/** Signing out, or forgetting a paired phone. Both remove this phone at the service. */
@Composable
fun ForgetQuestion(account: Account, paired: Boolean, onNo: () -> Unit) {
    val work = rememberWork { it.accountWords() }
    val offline = work.error != null
    Ask(
        title = if (paired) "Forget this computer?" else "Sign out?",
        text = when {
            offline -> "The service could not be told. You can still remove everything from this phone, and then remove the phone on the computer in Settings, Devices & remote."
            paired -> "This phone can then no longer reach it. To come back you need a new code from the computer."
            else -> "This phone is removed from your account and forgets your computers."
        },
        yes = if (offline) "Remove from this phone" else if (paired) "Forget it" else "Sign out",
        work = work,
        onNo = onNo,
    ) { work.run { account.forget(anyway = offline) } }
}
