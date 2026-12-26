package app.zerohead.mobile.ui

import androidx.compose.foundation.background

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.selection.selectable
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.compose.LifecycleResumeEffect
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.navigation.NavDestination.Companion.hasRoute
import androidx.navigation.NavHostController
import androidx.navigation.compose.NavHost
import androidx.navigation.compose.composable
import androidx.navigation.compose.currentBackStackEntryAsState
import androidx.navigation.compose.rememberNavController
import androidx.navigation.toRoute
import app.zerohead.mobile.data.Changes
import app.zerohead.mobile.data.Account
import app.zerohead.mobile.data.Computer
import app.zerohead.mobile.data.Live
import app.zerohead.mobile.data.Stage
import app.zerohead.mobile.data.rememberLive
import app.zerohead.mobile.model.Agent
import app.zerohead.mobile.model.Company
import app.zerohead.mobile.model.Inbox
import app.zerohead.mobile.rpc.ConnectionState
import app.zerohead.mobile.rpc.Problem
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.serialization.Serializable

@Serializable data object HomeRoute
@Serializable data object InboxRoute
@Serializable data object ChatsRoute
@Serializable data object TasksRoute
@Serializable data object SettingsRoute
@Serializable data class ItemRoute(val id: String)
@Serializable data class ApprovalRoute(val id: String)
@Serializable data class ChatRoute(val task: String, val name: String)
@Serializable data class TaskRoute(val id: String)
@Serializable data object NewTaskRoute

/** What every screen of one company works with. */
class Place(
    val computer: Computer,
    val company: Company,
    val api: Computer.CompanyApi,
    val agents: Live<List<Agent>>,
    val inbox: Live<Inbox>,
    val nav: NavHostController,
) {
    val agentList: List<Agent> get() = agents.value.orEmpty()

    /** Named for the company, so a switch never shows what belongs to another one. */
    fun key(name: String) = "${company.id}/$name"
}

/** Everything behind an open computer. */
@Composable
fun Shell(account: Account, stage: Stage.Open, appVersion: String) {
    val computer = stage.api
    val scope = rememberCoroutineScope()
    val connection by computer.rpc.state.collectAsStateWithLifecycle()
    // The phone may have slept for hours, and then the socket is dead without knowing it.
    LifecycleResumeEffect(computer) {
        val check = scope.launch { computer.rpc.checkAlive() }
        onPauseOrDispose { check.cancel() }
    }
    val blocked = connection as? ConnectionState.Blocked
    if (blocked != null) {
        BlockedScreen(account, stage, blocked.problem)
        return
    }
    val companies = rememberLive(computer, "companies", Changes::companies) { computer.companies() }
    var chosen by rememberSaveable { mutableStateOf<String?>(null) }
    val all = companies.value
    val company = all.orEmpty().let { list -> list.firstOrNull { it.id == chosen } ?: list.firstOrNull() }

    Column(Modifier.fillMaxSize()) {
        ConnectionLine(connection)
        when {
            company != null -> CompanyShell(account, stage, appVersion, company, all.orEmpty()) { chosen = it }
            all != null -> Column(Modifier.padding(Sides)) {
                Text("No company yet.", Modifier.padding(top = 40.dp, bottom = 10.dp), style = Zh.type.title)
                Note("Open zerohead on your computer and make your first bot or company there. It then shows up here by itself.")
            }
            companies.error != null -> Column(Modifier.padding(Sides)) {
                Trouble(companies.error)
                PlainButton("Try again") { companies.refresh() }
            }
            else -> Loading()
        }
    }
}

/** One quiet line while the computer is not there. A short interruption says nothing. */
@Composable
private fun ConnectionLine(connection: ConnectionState) {
    var shown by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(connection) {
        when (connection) {
            is ConnectionState.Connected -> shown = null
            is ConnectionState.Waiting -> {
                if (connection.problem == Problem.NETWORK) delay(1_500)
                shown = "${connection.problem.title}. ${connection.problem.message}"
            }
            else -> if (shown == null) {
                delay(3_000)
                shown = "Connecting to your computer."
            }
        }
    }
    shown?.let {
        Text(
            it,
            Modifier.fillMaxWidth().background(Zh.colors.raised).padding(horizontal = Sides, vertical = 8.dp)
                .semantics { liveRegion = LiveRegionMode.Polite },
            style = Zh.type.small,
        )
    }
}

@Composable
private fun BlockedScreen(account: Account, stage: Stage.Open, problem: Problem) {
    val work = rememberWork()
    var forgetting by remember { mutableStateOf(false) }
    val paired = stage.signIn.paired
    // Only a new sign-in helps with these, so trying again is not offered first.
    val gone = problem == Problem.SIGNED_OUT || problem == Problem.DEVICE_REMOVED || problem == Problem.COMPUTER_UNLINKED
    Column(Modifier.fillMaxSize().padding(Sides), verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Text(problem.title, Modifier.padding(top = 40.dp).semantics { heading() }, style = Zh.type.title)
        Text(problem.message, style = Zh.type.body)
        if (!gone) MainButton("Try again", Modifier.fillMaxWidth()) { stage.api.rpc.retryNow() }
        if (!paired && problem != Problem.SIGNED_OUT) {
            OutlineButton("Choose a computer", Modifier.fillMaxWidth(), !work.busy) { work.run { account.leaveComputer() } }
        }
        Trouble(work.error)
        PlainButton(if (paired) "Forget this computer" else "Sign out", Modifier.fillMaxWidth()) { forgetting = true }
    }
    if (forgetting) ForgetQuestion(account, paired) { forgetting = false }
}

private class Tab(val route: Any, val label: String, val icon: ImageVector)

private val TABS = listOf(
    Tab(HomeRoute, "Home", Icons.House),
    Tab(InboxRoute, "Inbox", Icons.Inbox),
    Tab(ChatsRoute, "Chats", Icons.Chats),
    Tab(TasksRoute, "Tasks", Icons.Tasks),
    Tab(SettingsRoute, "Settings", Icons.Settings),
)

@Composable
private fun CompanyShell(
    account: Account,
    stage: Stage.Open,
    appVersion: String,
    company: Company,
    companies: List<Company>,
    onCompany: (String) -> Unit,
) {
    val computer = stage.api
    val api = remember(computer, company.id) { computer.company(company.id) }
    LaunchedEffect(api) { computer.rpc.follow(setOf(company.id)) }
    val agents = rememberLive(computer, "${company.id}/agents", Changes::agents) { api.agents() }
    val inbox = rememberLive(computer, "${company.id}/inbox", Changes::inbox) { api.inbox() }
    val nav = rememberNavController()
    val here = remember(company, api, agents, inbox, nav) { Place(computer, company, api, agents, inbox, nav) }
    val at by nav.currentBackStackEntryAsState()
    val tab = TABS.firstOrNull { at?.destination?.hasRoute(it.route::class) == true }

    Column(Modifier.fillMaxSize()) {
        NavHost(nav, HomeRoute, Modifier.weight(1f)) {
            composable<HomeRoute> { HomeScreen(here) }
            composable<InboxRoute> { InboxScreen(here) }
            composable<ChatsRoute> { ChatsScreen(here) }
            composable<TasksRoute> { TasksScreen(here) }
            composable<SettingsRoute> {
                SettingsScreen(account, stage, appVersion, company, companies) { id ->
                    nav.popBackStack(HomeRoute, inclusive = false)
                    onCompany(id)
                }
            }
            composable<ItemRoute> { ItemScreen(here, it.toRoute<ItemRoute>().id) }
            composable<ApprovalRoute> { ApprovalScreen(here, it.toRoute<ApprovalRoute>().id) }
            composable<ChatRoute> { entry -> entry.toRoute<ChatRoute>().let { ChatScreen(here, it.task, it.name) } }
            composable<TaskRoute> { TaskScreen(here, it.toRoute<TaskRoute>().id) }
            composable<NewTaskRoute> { NewTaskScreen(here) }
        }
        if (tab != null) {
            Tabs(tab, needs = inbox.value?.needsCount ?: 0) { next ->
                nav.navigate(next.route) {
                    popUpTo(HomeRoute) { saveState = true }
                    launchSingleTop = true
                    restoreState = true
                }
            }
        }
    }
}

@Composable
private fun Tabs(current: Tab, needs: Int, onTab: (Tab) -> Unit) {
    val colors = Zh.colors
    Hairline()
    Row(Modifier.fillMaxWidth().background(colors.side)) {
        for (tab in TABS) {
            val on = tab === current
            val tint = if (on) colors.text else colors.textMuted
            Column(
                Modifier.weight(1f).heightIn(min = 58.dp).selectable(on, role = Role.Tab) { onTab(tab) }.padding(vertical = 8.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(2.dp),
            ) {
                Box {
                    Glyph(tab.icon, null, tint = tint)
                    if (tab.route == InboxRoute && needs > 0) Box(Modifier.align(Alignment.TopEnd)) { Dot(colors.light) }
                }
                Text(
                    if (tab.route == InboxRoute && needs > 0) "Inbox $needs" else tab.label,
                    style = Zh.type.small.copy(color = tint, fontSize = 12.sp),
                    maxLines = 1,
                )
            }
        }
    }
}

/** The big title of a tab's own screen. */
@Composable
fun TabTitle(title: String, note: String?) {
    Column(Modifier.padding(top = 28.dp, bottom = 8.dp)) {
        Text(title, Modifier.semantics { heading() }, style = Zh.type.title)
        if (note != null) Note(note, Modifier.padding(top = 6.dp))
    }
}
