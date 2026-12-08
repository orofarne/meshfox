<!-- meshfox:canvas -->
# Nested groups
<!-- meshfox:node id="root" type="group" -->
<!-- meshfox:option name="unfold" -->

## About this map
<!-- meshfox:node id="about" x=40 y=40 w=1000 h=170 -->

The root of this file is a `group`, so there is no frame and no card around the
document: it is a free board, like a Miro or Obsidian canvas. Below it, two
groups each hold a card and a group of their own (a group's body is always
empty, so what a group is for is said in the cards inside it). A card's `x`/`y`
is relative to the group it sits in, and every level adds its own anchor.

The arrows are ordinary `meshfox:edge` lines between cards that live in
different groups, one of them across two levels. Press **Edit** in the browser
to see the root's frame; in the terminal, `d` draws the groups as nested frames.

## Backend
<!-- meshfox:node id="backend" type="group" x=40 y=330 -->

### API
<!-- meshfox:node id="api" x=0 y=0 w=240 h=120 -->

REST endpoints. The arrow to **UI** crosses into another group.

### Database
<!-- meshfox:node id="db" type="group" x=0 y=210 -->

#### Schema
<!-- meshfox:node id="schema" x=0 y=0 w=240 h=120 -->

Tables and keys. On the board at `(40, 540)`.

#### Migrations
<!-- meshfox:node id="migrations" x=340 y=0 w=240 h=120 -->
<!-- meshfox:edge from="schema" -->

Versioned changes.

## Frontend
<!-- meshfox:node id="frontend" type="group" x=840 y=330 -->

### UI
<!-- meshfox:node id="ui" x=0 y=0 w=240 h=120 -->
<!-- meshfox:edge from="api" label="HTTP" -->

Pages.

### Widgets
<!-- meshfox:node id="widgets" type="group" x=0 y=210 -->

#### Form
<!-- meshfox:node id="form" x=0 y=0 w=240 h=120 -->
<!-- meshfox:edge from="schema" label="validates against" -->

Inputs. The arrow from **Schema** comes from two levels away.

#### Button
<!-- meshfox:node id="button" x=280 y=0 w=200 h=120 -->
<!-- meshfox:edge from="form" -->

Submit.
