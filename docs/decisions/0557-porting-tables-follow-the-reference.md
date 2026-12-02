# 0557: The porting tables follow the reference docs

Date: 2026-12-02. Status: accepted (in progress). Focuses 2 (limited context), 1 (modularity).

## Context

The Unity and Unreal tables told agents that features were missing which have since landed.
Porting agents then worked around things that exist.

## Decision

Each `gap` and `rewrite` entry is checked against the reference docs. A test fails when a
`marionette` field names a component, resource, `engine` call or operation the reference
docs do not list. A remaining gap names the roadmap package that closes it.
