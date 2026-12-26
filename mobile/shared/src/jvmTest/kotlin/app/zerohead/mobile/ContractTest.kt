@file:OptIn(ExperimentalSerializationApi::class)

package app.zerohead.mobile

import app.zerohead.mobile.model.*
import app.zerohead.mobile.ui.DarkPalette
import app.zerohead.mobile.ui.LightPalette
import app.zerohead.mobile.ui.Palette
import androidx.compose.ui.graphics.Color
import kotlinx.serialization.ExperimentalSerializationApi
import kotlinx.serialization.KSerializer
import kotlinx.serialization.descriptors.elementNames
import kotlin.math.abs
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

/** What this app says by hand, checked against where it comes from. */
class ContractTest {
    private val generated = repo.resolve("web/src/api/generated")

    private fun type(name: String) = generated.resolve("$name.ts").readText().replace(Regex("/\\*.*?\\*/", RegexOption.DOT_MATCHES_ALL), "")

    @Test
    fun everyFieldIsOneTheComputerSends() {
        val models: Map<String, KSerializer<*>> = mapOf(
            "Company" to Company.serializer(),
            "Agent" to Agent.serializer(),
            "Task" to Task.serializer(),
            "TaskComment" to TaskComment.serializer(),
            "Run" to Run.serializer(),
            "InboxItem" to InboxItem.serializer(),
            "InboxListResult" to Inbox.serializer(),
            "ExternalAction" to ExternalAction.serializer(),
            "DeleteRequest" to DeleteRequest.serializer(),
            "AskRequest" to AskRequest.serializer(),
            "ApprovalAsker" to ApprovalAsker.serializer(),
            "ApprovalHandoff" to ApprovalHandoff.serializer(),
            "Approval" to Approval.serializer(),
            "ApprovalPayloadPart" to ApprovalPayloadPart.serializer(),
            "ApprovalPayload" to ApprovalPayload.serializer(),
            "BotPreview" to BotPreview.serializer(),
            "BotThread" to BotThread.serializer(),
            "BotRow" to BotRow.serializer(),
            "BotChatsListResult" to BotList.serializer(),
            "BotWait" to BotWait.serializer(),
            "BotRun" to BotRun.serializer(),
            "BotConversation" to BotConversation.serializer(),
            "Attachment" to Attachment.serializer(),
            "BotEntry" to BotEntry.serializer(),
            "BotEntriesPage" to BotPage.serializer(),
        )
        for ((name, serializer) in models) {
            val text = type(name)
            val descriptor = serializer.descriptor
            descriptor.elementNames.forEachIndexed { index, field ->
                val found = Regex("\\b\"?$field\"?(\\??): ([^,;|]*(\\| null)?)").find(text)
                assertTrue(found != null, "$name.$field is not in $name.ts")
                // A field that can be missing or null must not be required here.
                val canBeMissing = found.groupValues[1] == "?" || found.groupValues[3].isNotEmpty()
                assertTrue(!canBeMissing || descriptor.isElementOptional(index), "$name.$field can be missing")
            }
        }
    }

    @Test
    fun everyMethodAndEventExists() {
        val methods = type("Methods")
        val sources = repo.resolve("mobile/shared/src/commonMain/kotlin").walk().filter { it.extension == "kt" }.map { it.readText() }.joinToString("\n")
        val used = Regex("(?:ask|read|change)\\(\"([a-z_]+\\.[a-z_]+)\"").findAll(sources).map { it.groupValues[1] }.toSet()
        assertTrue(used.size > 20, "found only $used")
        for (method in used) assertTrue("\"$method\"" in methods, "$method is not a method")
        val events = type("Event")
        val changes = repo.resolve("mobile/shared/src/commonMain/kotlin/app/zerohead/mobile/data/Changes.kt").readText().substringAfter("object Changes")
        for (event in Regex("\"([a-z_]+\\.[a-z_]+)\"").findAll(changes).map { it.groupValues[1] }) {
            assertTrue("\"$event\"" in events, "$event is not an event")
        }
        // And whether each one changes something is what the web app says too.
        val kinds = repo.resolve("web/src/api/methodKinds.ts").readText().substringAfter("MUTATING_METHODS").substringBefore("]);")
        val reads = Regex("(?:ask|read)\\(\"([a-z_]+\\.[a-z_]+)\"").findAll(sources).map { it.groupValues[1] }
        for (method in reads) assertTrue("\"$method\"" !in kinds, "$method changes something")
    }

    @Test
    fun theColoursAreTheTokens() {
        val css = repo.resolve("design/tokens.css").readText()
        fun block(start: String) = css.substringAfter(start).substringBefore("\n}")
        check(DarkPalette, block("/* Dark (default). */\n:root"))
        check(LightPalette, block("\n:root[data-theme=\"light\"]"))
    }

    private fun check(palette: Palette, tokens: String) {
        val colours = mapOf(
            "working-page" to palette.page, "working-side" to palette.side, "working-raised" to palette.raised,
            "line" to palette.line, "text" to palette.text, "text-secondary" to palette.textSecondary,
            "text-muted" to palette.textMuted, "water" to palette.water, "light" to palette.light, "done" to palette.done,
            "action" to palette.action, "action-text" to palette.actionText, "field-line" to palette.fieldLine,
        )
        for ((name, colour) in colours) {
            val value = Regex("--$name:\\s*([^;]+);").find(tokens)!!.groupValues[1]
            val wanted = if (value.startsWith("#")) {
                Color(0xFF000000 or value.drop(1).toLong(16))
            } else {
                val (r, g, b, a) = Regex("[\\d.]+").findAll(value).map { it.value.toFloat() }.toList()
                Color(r / 255, g / 255, b / 255, a)
            }
            assertEquals(wanted.red, colour.red, 0.003f, name)
            assertEquals(wanted.green, colour.green, 0.003f, name)
            assertEquals(wanted.blue, colour.blue, 0.003f, name)
            assertTrue(abs(wanted.alpha - colour.alpha) < 0.003f, name)
        }
    }
}
