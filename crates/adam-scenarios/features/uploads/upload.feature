Feature: a file over the inline limit goes to the store by an upload slot (uploads/v1)

  Background:
    Given a presigning store and thread tools that sign upload slots
    And the inline limit is 1000 bytes

  Scenario: a file over the inline limit goes by an upload slot
    Given a message that activated uploads and carries the thread-tools grant
    When the agent shares a text file of 3000 bytes
    Then the thread tools were asked for one slot, with the file's name, size and SHA-256
    And the store received exactly one PUT with the file's bytes
    And the artifact names the upload id and holds no bytes

  Scenario: a file at the inline limit stays inline and asks for no slot
    Given a message that activated uploads and carries the thread-tools grant
    When the agent shares a text file of 1000 bytes
    Then the artifact is the raw file of 1000 bytes
    And the thread tools were asked for no slot
    And the store received no PUT

  Scenario: the PUT carries what the presign said
    Given a message that activated uploads and carries the thread-tools grant
    When the agent shares a text file of 3000 bytes
    Then the PUT went to the signed path and query
    And the PUT carried every signed header with its signed value
    And the PUT carried no thread-tools credential

  Scenario Outline: a slot the orchestrator refuses is an error with its code
    Given a message that activated uploads and carries the thread-tools grant
    And the thread tools refuse the slot with "<code>"
    When the agent shares a text file of 3000 bytes
    Then the tool result is an error naming "<code>"
    And no artifact is shared
    And the store received no PUT

    Examples:
      | code          |
      | too_large     |
      | over_limit    |
      | not_activated |
      | task_over     |
      | unavailable   |

  Scenario: a slot the store refuses as expired is an error and is not retried
    Given a message that activated uploads and carries the thread-tools grant
    And the store answers the PUT with status 403
    When the agent shares a text file of 3000 bytes
    Then the tool result is an error naming status 403
    And no artifact is shared
    And the store received exactly one PUT with the file's bytes

  Scenario Outline: with no way to upload, a big file is refused and never inlined
    Given <message>
    When the agent shares a text file of 3000 bytes
    Then the tool result says the file is too large to share inline and uploads are not available
    And no artifact is shared
    And the thread tools were asked for no slot
    And the store received no PUT

    Examples:
      | message                                                                          |
      | a message that activated uploads and carries no thread-tools grant              |
      | a message that did not activate uploads and carries the thread-tools grant      |

  Scenario: the URL, the signature and the upload id stay out of what the model and the person see
    Given a message that activated uploads and carries the thread-tools grant
    When the agent shares a text file of 3000 bytes
    Then neither the model's text, the journal, the events nor the log hold the URL, the signature or the file's bytes
    And neither the model's text, the events nor the log hold the upload id

  Scenario: the same holds when the slot or the store refuses
    Given a message that activated uploads and carries the thread-tools grant
    And the store answers the PUT with status 403
    When the agent shares a text file of 3000 bytes
    Then neither the model's text, the journal, the events nor the log hold the URL, the signature or the file's bytes
    And neither the model's text, the events nor the log hold the upload id

  Scenario: the client reports an expired or refused slot with its class
    Given a message that activated uploads and carries the thread-tools grant
    And the store answers the PUT with status 403
    When the upload client sends a text file of 3000 bytes
    Then the upload client fails with the store's status 403
    And the upload client's error shows no URL, signature or token

  Scenario: the client reports the orchestrator's refusal code
    Given a message that activated uploads and carries the thread-tools grant
    And the thread tools refuse the slot with "over_limit"
    When the upload client sends a text file of 3000 bytes
    Then the upload client fails with a refusal coded "over_limit"
    And the store received no PUT
