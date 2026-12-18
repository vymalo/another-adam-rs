# Features

The three pieces are independent and each degrades on its own: an agent that lists no extension on its card gets
messages without the metadata, so `show` and `ui_catalog` find no catalog and answer in text (`questions` needs none); an agent that does not set the
inbound function reads a screen's action as JSON text.

`Ui::screen().requiring_an_offer()` also **leaves `show` and `ui_catalog` out of the run's tools** (`ToolSource::withhold`, `Withheld::unlisted`)
when the message's renderer offered no catalog this turn, or none the thread names (`adam-engine` uses it; the default source and `ThreadTools` keep both): a tool the model is offered must work, and these
two can only say "answer in text" there. An embedded host that draws no surface (the desktop app's agent) is such a screen. An offer of
the current catalog keeps them.

## Features
