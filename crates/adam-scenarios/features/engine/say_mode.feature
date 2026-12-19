Feature: a Say picks the mode of its run
  The engine takes the modes of the agent's folder (agent-mode/v1, ADR 0039). A message that names
  a mode works in it, as a served message does. The `@pending` scenarios state what gap 33 means.
  They fail until `Say::with_mode` exists, and the harness fails them if they pass with the tag on.

  Scenario: a message that names no mode keeps the agent's own tools
    Given an engine whose agent folder declares the modes "build" and "plan"
    When the person says "look around" with no mode
    Then the model is offered "write_file"
    And the model is offered "read_file"

  @pending
  Scenario: a declared mode narrows the tools and adds its words
    Given an engine whose agent folder declares the modes "build" and "plan"
    When the person says "look around" with the mode "plan"
    Then the model is offered "read_file"
    And the model is not offered "write_file"
    And the prompt holds "propose, change nothing"

  @pending
  Scenario Outline: a mode the agent does not declare is refused
    Given an engine whose agent folder declares the modes "build" and "plan"
    When the person says "hi" with the mode "<name>"
    Then the engine refuses with "mode_not_offered"
    And the model got no request

    Examples:
      | name |
      | ship |
      | Plan |
