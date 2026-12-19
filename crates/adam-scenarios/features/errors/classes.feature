Feature: an error class tells the caller what to do
  Scenario Outline: the class decides whether to retry and whether to alert
    Given an error of class "<class>"
    Then retrying is "<retry>"
    And alerting an operator is "<alert>"

    Examples:
      | class     | retry | alert |
      | Transient | yes   | no    |
      | Conflict  | yes   | no    |
      | Invalid   | no    | no    |
      | Corrupt   | no    | yes   |

  Scenario: a bad input is permanent
    Given an error of class "Invalid"
    Then the error is permanent

  @linux
  Scenario: a tag limits a scenario to one OS, here Linux
    Given an error of class "Internal"
    Then alerting an operator is "yes"
