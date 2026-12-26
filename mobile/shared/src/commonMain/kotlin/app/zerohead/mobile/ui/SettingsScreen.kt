package app.zerohead.mobile.ui

import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.zerohead.mobile.data.Account
import app.zerohead.mobile.data.Stage
import app.zerohead.mobile.model.Company
import app.zerohead.mobile.rpc.ConnectionState

/** This phone, its computer, and which company is shown. */
@Composable
fun SettingsScreen(
    account: Account,
    stage: Stage.Open,
    appVersion: String,
    company: Company,
    companies: List<Company>,
    onCompany: (String) -> Unit,
) {
    val connection by stage.api.rpc.state.collectAsStateWithLifecycle()
    val paired = stage.signIn.paired
    val work = rememberWork()
    var forgetting by remember { mutableStateOf(false) }
    LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(Sides, 0.dp, Sides, 32.dp)) {
        item {
            TabTitle("Settings", null)
            Heading("Computer")
            val version = (connection as? ConnectionState.Connected)?.server?.version
            ListRow(stage.computer.name, if (version != null) "Connected, zerohead $version" else "Not connected right now", null)
            stage.signIn.email?.let { ListRow("Signed in", it, null) }
        }
        if (companies.size > 1) {
            item { Heading("Company") }
            items(companies, { it.id }) { one -> Choice(one.name, null, one.id == company.id) { onCompany(one.id) } }
        }
        item {
            Heading("Everything else")
            Note("Agents, budgets, connected apps and the other settings are in zerohead on your computer, or at connect.zerohead.app in the browser.")
            if (!paired) PlainButton("Choose another computer", Modifier.padding(top = 12.dp), !work.busy) { work.run { account.leaveComputer() } }
            PlainButton(if (paired) "Forget this computer" else "Sign out") { forgetting = true }
            Trouble(work.error)
            Note("zerohead for phones $appVersion", Modifier.padding(top = 12.dp))
        }
    }
    if (forgetting) ForgetQuestion(account, paired) { forgetting = false }
}
