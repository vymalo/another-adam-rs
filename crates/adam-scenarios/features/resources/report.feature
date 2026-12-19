Feature: the process's pools are reported as resources/v1
  An engine reports what its pools hold (ADR 0065 decision 9). A served agent says the same report
  to the callers its deployment names, as the extension `resources/v1` (ADR 0117, parity gap 27).
  One mapping makes both shapes, so they cannot differ.

  Scenario: a limited pool says its limit and what it holds
    Given an engine whose process admits 2 model calls and 4 tool calls
    And a tool call holds a seat
    When the served resource report is read
    Then the served report says "modelCalls" has limit 2 and holds 0
    And the served report says "toolCalls" has limit 4 and holds 1
    And the served report says "processes" has no limit

  Scenario: a pool with no ceiling says null and never zero
    Given an engine whose process admits 2 model calls and 4 tool calls
    When the served resource report is read
    Then the served report says "git" has no limit
    And the served report says "commandMemory" has no limit
    And the served report names no device

  Scenario: an engine given no admission reports every pool with no ceiling
    Given an engine with no admission
    When the served resource report is read
    Then the served report lists the 7 pools by their camel case names
    And the served report says "runs" has no limit

  Scenario: only a named caller is a recipient
    Given a deployment that names the callers "token-1" and "token-3"
    Then "token-1" is sent the report
    And "token-3" is sent the report
    And "token-0" is not sent the report

  Scenario: a deployment that names nobody sends the report to nobody
    Given a deployment that names no caller
    Then "token-0" is not sent the report
