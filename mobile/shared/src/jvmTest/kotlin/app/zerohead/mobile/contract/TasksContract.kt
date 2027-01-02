package app.zerohead.mobile.contract

import app.zerohead.mobile.model.Run
import app.zerohead.mobile.model.RunLogEntry
import app.zerohead.mobile.model.Task
import app.zerohead.mobile.model.TaskBegan
import app.zerohead.mobile.model.TaskComment
import app.zerohead.mobile.model.TaskCost
import app.zerohead.mobile.model.TaskTrackerLink
import app.zerohead.mobile.model.TaskWorktree
import app.zerohead.mobile.model.UiBlock

class TasksContract : Contract(
    "Task" to Task.serializer(), "TaskComment" to TaskComment.serializer(), "Run" to Run.serializer(),
    "RunLogEntry" to RunLogEntry.serializer(), "TaskWorktree" to TaskWorktree.serializer(),
    "TaskTrackerLinkSummary" to TaskTrackerLink.serializer(), "TaskCostRow" to TaskCost.serializer(),
    "TaskBegan" to TaskBegan.serializer(), "UiBlockRecord" to UiBlock.serializer(),
)
