# Routines

A **routine** is a prompt that runs by itself: a label, the prompt, **How it's done**, and a schedule, or none for a routine you only run by hand. Each run makes an intent and sends it, as **Send** does, so a run's agent works in a worktree of the routine's repository and you follow it as you follow any agent.

Each runtime keeps its own routines ([Workspaces](workspaces.md)): its daemon holds them, runs them on its own clock, and counts their runs against its own caps. The app shows the routines of the runtime shown, and a switch of runtime shows the other runtime's.

Contents: [the Routines view](#the-routines-view), [making a routine](#making-a-routine), [the schedule](#the-schedule), [the caps](#the-caps), [run now](#run-now), [history](#history), [the calendar](#the-calendar), [the badge](#the-badge), [runs kept open and work waiting](#runs-kept-open-and-work-waiting), [notices](#notices), [intents a routine made](#intents-a-routine-made), [restarting this computer's daemon](#restarting-this-computers-daemon), [the mention](#the-mention), [not built yet](#not-built-yet).

## The Routines view

The **Routines** button on the left, under the Workspace card, opens the view. It takes the place of the chats and of the rail until you press an agent, or the button again. Its heading says "Routines on" and the runtime's name. It opens on cards: **New routine** first, then a card for each routine with its schedule, its next run (or "Paused"), and its last run ("Last run: Failed", or "Not run yet"). A card may also say "Made by a newer Helmsmith" (it is read and run, never changed here) or "Changed outside the app" (changed through the API since you last opened it). While no routine is made the view says "A routine runs a prompt by itself, on a schedule or when you run it."; while the routines are read, "Reading the routines…"; when they could not be read, "Could not read the routines." with **Try again**.

At the header's end, **Cards** and **Calendar** switch what the view opens on: the cards, or [the calendar](#the-calendar) in their place. The view opens on the cards; the switch keeps its side while the app runs.

A card opens the routine's page: its label, its schedule, **Run now**, **Pause** (or **Resume**), **Edit** and **Delete…**, then its History. The header names the routine; its first part goes back to the cards, and the routine's name opens a list of the routines with a search. ⌘] and ⌘[ show the next and the previous routine, by label. While the form shows, they do nothing, so a routine being edited never goes from view.

**Delete…** asks first: "A run waiting to start is not run. Runs already started go on."

## Making a routine

**New routine** and **Edit** open the form in place of the detail. Its fields, top to bottom:

- **Label** and **Prompt**: both needed ("A routine needs a label.", "A routine needs a prompt.").
- **How it's done**: "Solo (one agent)" today. The chief of staff's items, "New goal" and "Message", are greyed with "Comes with the chief of staff's turns"; "Fleet" is greyed with "Comes when flows run in the app".
- **When**: "On demand", a preset, or "Custom" ([the schedule](#the-schedule)).
- **Time zone** and **If a run is missed** ("Run once when back" or "Skip"), while the routine has a schedule.
- **Runtime**: the runtime shown, which you do not choose here.
- **Repository**, **Other repositories** and **Kind**. A scheduled routine needs a repository ("A scheduled routine needs a repository.").
- **Advanced**: **Program**, **Model** and **Thinking** ("As Send chooses" leaves each as **Send** would choose it), **Runs a day** and **Runs kept open**.

Under the fields the form says "A routine's agents have full access, as any intent's agent has." **Save routine** (or **Save changes** for an edit) saves it, and **Cancel** drops what you typed. Escape closes the form and keeps what you typed until you open it again from the same button.

If the routine is changed elsewhere while you edit it, the form says "This routine changed since you opened it. Save replaces it with what you see here."

## The schedule

When's presets are "Every day", "Weekdays", "Every week", "Every few hours", "Every month" and "Several times a day", each with its times. "Custom" takes cron lines: "Cron lines, one per row: minute, hour, day of month, month, day of week. When both days are set, a day matches if either does." A time is written as HH:MM ("Write the time as HH:MM, from 00:00 to 23:59.").

The daemon checks the schedule as you type it and shows **Next runs**. It refuses a schedule whose runs come less than 15 minutes apart, and one that never runs. If the check cannot be made, the form says "The schedule could not be checked. The daemon checks it again when you save."

The time zone is this computer's when a new routine is made. If it cannot be read: "Helmsmith could not read this computer's time zone, so UTC is used. Type another to change it."

The list and the form read a preset as the daemon does, so one saved as every 6 hours from 8:00 reads back as "Every 6 hours from 2:00 AM": the earliest of its hours.

## The caps

**Runs a day** is the routine's own cap: how many of its runs start in 24 hours. "No limit" lifts only that cap: "No limit lifts only this routine's cap. This runtime still starts at most 50 routine runs and automatic operations a day." The 50 a day are shared with the automatic runs of prompt-based operations ([Plugins](plugins.md#prompt-based-operations)), and so are the 3 that start at once.

## Run now

**Run now** shows what the run would do first: the message its agent gets, the repository, and where it works. Its **Run now** starts it, and **Cancel** closes it. The daemon refuses Run now with its own sentence, for example while the routine's last run is still working. If it does not answer in time: "The daemon did not answer in time. Look at History to see whether the run started."

## History

History lists the routine's runs, newest first, with when, who started it ("You", "Schedule", or "Late" for a run made up after a miss) and its state with its reason. **Show older** reads more. A run's states:

- **Waiting to start**: held by the gate, or started with its intent queued. **Cancel** ends it.
- **Skipped**: not started, for a reason you may act on, for example "the last run is waiting for your answer".
- **Missed**: due times that passed while nothing could run them, as one row: "This computer was asleep, or its clock was changed."
- **Not run**: for example "it was held too long", or "cancelled by you".
- **Failed**: the run could not start, for example "the run's intent could not be made".

A run with an intent offers **Open intent**, and **Open chat** while its agent is open. With no runs, History says "No runs yet."

## The calendar

**Calendar**, at the end of the cards' header, shows the shown runtime's routines on a calendar in the cards' place; **Cards** shows the cards again. **New routine** is on the cards' side.

The calendar shows a week: days across, from this Mac's first day of the week (System Settings, General, Language & Region; Monday if it cannot be read), and hours down, in this computer's time zone. **Previous week**, **Today** and **Next week** move it. Under them it says what it is:

> Each block is a time a routine is due, or a run that happened. Past runs are coloured by what happened: point at one to read why. A routine's times are changed in its form; the calendar only shows them.
>
> A routine run on demand shows here only when it runs. A paused routine shows no times ahead.

The calendar only shows times: nothing is changed from it. Its legend names each mark:

- **Due: A time the routine is due to run.**
- **Ran: The run started.**
- **Waiting to start: The run waits for a limit, a hold or a free slot, and starts if it can.**
- **Skipped: Not started: the last run was still working, or waiting for your answer.**
- **Missed: Not started: Helmsmith was not running, this computer was asleep, or the routine clock was late.**
- **Not run: Not started: a cap, a limit or a problem stopped it. Runs that failed show here too.**
- **Busy hour: More than 3 routines are due within an hour. This runtime starts at most 3 automatic runs at once, so some wait.**
- **Near the daily limit: About 40 or more routine runs on this day. This runtime starts at most 50 routine runs and automatic operations in any 24 hours, runs by hand included, so later runs may not run.**
- **Many times a day: A routine due every hour or more often is drawn as one band. Open it to list its times.**

Each block's name and tooltip say its routine, its time, its state and its reason, for example "Start of day, 8:50 AM: Not run: this routine's program is held on this runtime". Where more than three blocks meet, the rest are one "more" block. A band or a "more" block opens a list of its times, each with its reason; a single block, or a row of that list, opens the routine's page with its History. Back, or the header's first part, returns to the calendar.

The keyboard, once the calendar has it (the **Routines** button gives it to the calendar while it shows): Left and Right move the day (past the week's edge, the week moves), Up and Down move through the day's blocks, Enter opens the selected block, and Escape closes an open list. ⌘] and ⌘[ do nothing on the calendar; on a routine's page they show the next and the previous routine, as from the cards.

**Week** and **Month** switch between the week and a month. The month shows each day of its whole weeks with its count of times, and small marks for a day with a run that did not start, a run waiting to start, a busy hour, or near the daily limit; days of the months around it are dimmed. **Previous month**, **Today** and **Next month** move it, and Left, Right, Up and Down move the selected day by a day or a week. A click on a day, or Enter, opens its week. A day's name says its count and its marks, for example "Mon, Jan 11: 5 times (3 due, 2 ran)". When a month holds too many times to count, the days past the point say a count with a "+", end "Too many times to count them all.", and a line says to show a week to see them. With nothing in the month it says "Nothing is due this month, and no routine ran."

A run made up after a miss is drawn when it started, since that is when its work began; History lists it at the time it was due, so the two do not disagree. A run by hand is drawn when you pressed **Run now**.

The busy hour and the daily limit marks are forecasts, counted by the runtime from the routines' times and runs. The 50 also counts automatic operations, which the calendar does not show, and it is counted over any 24 hours, where the mark counts a day.

While it reads the calendar says "Reading the calendar…"; when it could not read, "Could not read the calendar." with **Try again**. With no routines it says "No routines yet. A routine's times show here once it has a schedule."; with nothing in the week, "Nothing is due this week, and no routine ran." When a week holds too many times to show, or the runtime was slow to read them, a line says from when.

## The badge

The Routines button carries the count of runs that need you, in the warning color: runs not run, failed or missed, and runs skipped because the last run waits for your answer. What you did yourself is never counted: a Cancel, a pause, an edit, a delete. The count clears for what the list showed when you open the view and when you leave it.

## Runs kept open and work waiting

**Runs kept open** says how many of the routine's runs keep their agent open; an older run's agent is closed and its worktree kept. On a repository without source control, only the last run stays open: "On a plain folder only the last run stays open: the next run resolves it first."

Under the detail's buttons, the work line says how many of the routine's runs have work not yet pushed or merged, for example "3 runs with work waiting". Its tooltip: "Work a run committed or left in its worktree that is not pushed or merged yet. It stays until you push, merge or discard it." The daemon reads each copy's own refs, with no fetch: work pushed to any remote, or merged into the branch it started from, is not counted. A container agent's work is read only once it delivered. History marks those runs "Work waiting".

The line opens the counted runs. Each offers **Open intent**, and **Open chat** while its agent is open; once its agent is closed, **Show worktree** on this computer, or where its worktree is on another runtime.

## Notices

Helmsmith tells you, as a notification, what a routine did that you did not do yourself: a run the schedule started, and a run that needs you. Your own **Run now**'s start, a Cancel, a pause, an edit and a delete are never told. A later state of the same run replaces its notice. A burst is told as the newest 3 and one count ("Routines").

## Intents a routine made

The Intents list hides the intents a routine made. Its filter menu's **From routines** shows them, each card marked with its routine's label. When they are all the list would show, it says "Intents a routine made are hidden. Turn on From routines to see them."

## Restarting this computer's daemon

This computer's runtime menu on the start page has **Restart daemon…**. It reads what runs first:

- nothing: Restart only starts this build's daemon;
- a daemon of a newer Helmsmith: the panel says "This runtime's daemon is from a newer Helmsmith. Update this app to connect.", with Close alone. It is never stopped;
- a daemon of this very build, an older build, or "It is another build of Helmsmith.": a question titled "Restart this computer's daemon?" says what stops, for example "Nothing is working in it." For this very build it says "This computer's daemon already runs this Helmsmith." first. Restart stops it and starts this build's.

The steps are **Stop the daemon**, **Start the daemon**, then **Connect** when the runtime is the one shown. A daemon that became newer between the question and Restart is not stopped either.

## The mention

Typing `@` in the prompt, at its start or after a space, offers what How it's done can be set to by name: "Chief of staff", and each flow by its id once flows are listed. Picking one sets How it's done and leaves the plain name in the prompt. At run time a mention is only text. Only Solo runs today, so every item is greyed with its reason.

## Not built yet

- The login item that runs routines while the app is closed.
- Data references: a run that hands records to its agent.
- Crew and Fleet runs.
- One list of every runtime's routines.
- Deleted routines' runs. They stay in the daemon for 30 days, and nothing lists them.
- A closed run's chat.
- A cleanup of the worktrees of closed runs.

Notices and the badge come from the runtime shown only: routines on a runtime that is not shown run without a notice. A program on hold for its sign-in holds its routines too. A held program's routines wait until you use that program once.
