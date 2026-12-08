<!-- meshfox:canvas -->
# Lifted edges
<!-- meshfox:node id="root" type="group" -->

## Backend
<!-- meshfox:node id="backend" type="group" x=40 y=40 -->

### API
<!-- meshfox:node id="api" x=0 y=0 w=240 h=120 -->

REST endpoints.

### Database
<!-- meshfox:node id="db" type="group" x=0 y=200 -->

#### Schema
<!-- meshfox:node id="schema" x=0 y=0 w=240 h=120 -->

Tables.

## Frontend
<!-- meshfox:node id="frontend" type="group" x=640 y=40 -->

### UI
<!-- meshfox:node id="ui" x=0 y=0 w=240 h=120 -->
<!-- meshfox:edge from="api" label="HTTP" -->

Pages.

### Widgets
<!-- meshfox:node id="widgets" type="group" x=0 y=200 -->

#### Form
<!-- meshfox:node id="form" x=0 y=0 w=240 h=120 -->
<!-- meshfox:edge from="schema" label="validates against" -->

Inputs.
