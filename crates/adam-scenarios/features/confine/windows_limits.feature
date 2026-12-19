@windows
Feature: a Windows command is held to its limits by a Job Object

  Scenario: a command over its memory limit is stopped and the reason is memory
    Given the command is held to 512 MiB of memory
    When it commits 1536 MiB of memory
    Then it was stopped for its 512 MiB memory limit

  Scenario: a command over its CPU time is stopped and the reason is CPU
    Given the command is held to 2 s of CPU time
    When it spins
    Then it was stopped for its 2 s CPU time limit

  Scenario: a program over the process count is refused
    Given the command is held to 1 process
    When it starts a second program
    Then it failed

  Scenario: the backend says what it does not enforce
    Then the backend says it does not enforce a file size
