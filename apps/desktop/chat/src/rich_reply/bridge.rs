//! Translate Sheprd's checked node tree, never arbitrary Moonframe elements.
//! Buttons keep an opaque slot number. Their messages stay on the card worker.
use {
    serde_json::{Value, json},
    sheprd_mods::{Action, Data, Node},
};

pub(crate) fn value(data: &Data) -> Value {
    match data {
        Data::Nil => Value::Null,
        Data::Bool(x) => json!(x),
        Data::Integer(x) => json!(x),
        Data::Number(x) => json!(x),
        Data::String(x) => json!(x),
        Data::List(items) => Value::Array(items.iter().map(value).collect()),
        Data::Map(map) => Value::Object(map.iter().map(|(k, v)| (k.clone(), value(v))).collect()),
    }
}

#[derive(Default)]
pub(crate) struct Controls {
    pub(crate) messages: Vec<Data>,
}

impl Controls {
    fn slot(&mut self, msg: &Data) -> usize {
        self.messages.push(msg.clone());
        self.messages.len()
    }

    fn action(&mut self, action: Option<&Action>) -> Option<usize> {
        match action {
            Some(Action::Message(msg)) => Some(self.slot(msg)),
            _ => None,
        }
    }

    fn children(&mut self, nodes: &[Node]) -> Vec<Value> {
        nodes.iter().map(|n| self.draw(n)).collect()
    }

    pub(crate) fn draw(&mut self, node: &Node) -> Value {
        match node {
            Node::Card(n) => {
                let mut children = self.children(&n.children);
                children.extend(self.children(&n.footer));
                json!({"element":"card","title":n.title,"children":children})
            },
            Node::Row(n) | Node::Column(n) => json!({
                "element":if matches!(node,Node::Row(_)) {"row"} else {"column"},
                "children":self.children(&n.children),"msg":self.action(n.action.as_ref()),"gap":n.gap.name(),
            }),
            Node::List(n) => json!({"element":"list","children":self.children(&n.items)}),
            Node::Button(n) => {
                let msg = (!n.disabled)
                    .then(|| self.action(Some(&n.action)))
                    .flatten();
                json!({"element":"button","label":n.label.as_deref().or(n.aria_label.as_deref()).unwrap_or("Action"),
                    "filled":n.filled,"msg":msg,"disabled":msg.is_none()})
            },
            Node::Toggle(n) => {
                json!({"element":"toggle","label":n.label,"on":n.on,"msg":self.slot(&n.msg)})
            },
            Node::Link(n) => json!({"element":"link","label":n.label,"url":n.url}),
            Node::Text(n) => {
                json!({"element":"text","text":n.text,"size":n.size.name(),"weight":n.weight.name(),"tone":n.tone.name()})
            },
            Node::Metric(n) => json!({"element":"metric","label":n.label,"value":n.value}),
            Node::Badge(n) => json!({"element":"badge","text":n.text,"tone":n.tone.name()}),
            Node::Progress(n) => json!({"element":"progress","value":n.value}),
            Node::Meter(n) => json!({"element":"meter","value":n.value,"label":n.label}),
            Node::Tooltip(n) => {
                json!({"element":"tooltip","text":n.text,"children":[self.draw(&n.child)]})
            },
            Node::Icon(_) => json!({"element":"icon"}),
            Node::Divider => json!({"element":"divider"}),
            Node::Spacer => json!({"element":"spacer"}),
            Node::Input(n) => {
                json!({"element":"input","label":n.label,"id":n.id,"value":n.value,"placeholder":n.placeholder})
            },
            Node::Slider(n) => {
                json!({"element":"slider","label":n.label,"id":n.id,"value":n.value,"min":n.min,"max":n.max,"step":n.step})
            },
            Node::Select(n) | Node::Tabs(n) => json!({
                "element":if matches!(node, Node::Tabs(_)) {"tabs"} else {"select"},
                "id":n.id,"label":n.label,"value":n.value,"options":n.options
            }),
            Node::Code(n) => json!({"element":"code","text":n.text,"language":n.language}),
            Node::Diagram(n) => {
                json!({"element":"diagram","source":n.source,"language":n.language})
            },
            Node::Chart(n) => {
                let points: Vec<_> = n
                    .points
                    .iter()
                    .map(|p| json!({"label":p.label,"value":p.value}))
                    .collect();
                json!({"element":"chart","points":points,"label":n.label,"unit":n.unit,"kind":n.kind.name()})
            },
            Node::Table(n) => {
                let columns: Vec<_> = n.columns.iter().map(|c| &c.title).collect();
                let rows:Vec<_>=n.rows.iter().map(|r|json!({
                    "children": self.children(&r.cells),"selected":r.selected,"msg":r.msg.as_ref().map(|msg|self.slot(msg))
                })).collect();
                json!({"element":"table","rows":rows,"columns":columns})
            },
        }
    }
}
