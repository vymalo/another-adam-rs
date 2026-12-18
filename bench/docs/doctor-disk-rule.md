# The bench: the disk rule

Part of [doctor and the dry run](doctor-and-the-dry-run.md).

An image already on the machine is space the run need not find. The check **passes when `free + the size (docker's .Size) of the coder image and of each present selected task image` is at least 20 GB**. It fails under 20 GB and warns under 100 GB on the same sum. So 8 GB free with a 12 GB coder image present passes; 8 GB free with none present fails.

**Just in time (the default; `--keep-images` gives the rule above).** Task images are removed after their runs, so only the coder counts as present.

* The floor is the coder image plus the largest task image plus 10 GB of margin, never under 20 GB. The margin covers unpacking layers, the bases and the results.
* It uses the sizes found, else 12 GB for the coder and 3.5 GB for a task image.
* It warns under the floor plus 30 GB. With nothing measured that is about 25.5 GB and 55.5 GB.
