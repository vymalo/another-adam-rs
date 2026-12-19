Feature: scenarios that the harness must judge correctly
  Scenario: passes
    Given an error of class "Transient"
    Then retrying is "yes"

  Scenario: a step fails
    Given an error of class "Invalid"
    Then retrying is "yes"

  Scenario: a step has no definition
    Given an error of class "Invalid"
    Then nobody wrote this step
