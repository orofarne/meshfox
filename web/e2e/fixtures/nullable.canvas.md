<!-- meshfox:canvas -->
# Nullable
<!-- meshfox:node id="root" -->
<!-- meshfox:option name="unfold" -->

## Fields
<!-- meshfox:node id="fields" -->

<!-- meshfox:var name="DAY" type="date" nullable default=null prompt="Day" -->
<!-- meshfox:var name="COUNT" type="int" nullable default="3" prompt="Count" -->
<!-- meshfox:var name="FLAG" type="bool" nullable default=null prompt="Flag" -->
<!-- meshfox:var name="ENVNAME" type="select" choices="dev,prod" nullable default=null prompt="Env" -->
<!-- meshfox:var name="TAGS" type="list" nullable default=null prompt="Tags" -->

```form name="ask" send="Apply"
field var="DAY"
field var="COUNT"
field var="FLAG"
field var="ENVNAME"
field var="TAGS"
```

```bash name="show" env="DAY,COUNT,FLAG,ENVNAME,TAGS" autorun
echo "day=${DAY-unset} count=${COUNT-unset} flag=${FLAG-unset} env=${ENVNAME-unset} tags=${TAGS-unset}"
```
