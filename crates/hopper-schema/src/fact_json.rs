//! JSON wire contracts shared by the manifest CLI and Rust program imports.
use serde::{Deserialize, Serialize};
extern crate alloc;
use alloc::{
    boxed::Box,
    collections::{BTreeMap, BTreeSet},
    format,
    string::String,
    vec::Vec,
};

/// Named same-transaction contracts, each encoded in consumer-to-origin preorder.
#[derive(Deserialize, Serialize)]
#[serde(transparent)]
pub struct AccountFacts(BTreeMap<String, Vec<Step>>);

/// One issuing instruction, its wire body and the roles protected until use.
#[derive(Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Step {
    pub program: [u8; 32],
    pub discriminator: Vec<u8>,
    pub body_size: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body_layout: Option<BodyLayout>,
    pub roles: Vec<Role>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<Parent>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub second_parent_offset: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub same_origin: Option<bool>,
}

#[derive(Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    State,
    Identity,
}

#[derive(Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Parent {
    pub history_role: usize,
    pub index_offset: usize,
}

/// A complete alignment-one body description. Struct fields have no padding.
#[derive(Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(untagged, deny_unknown_fields)]
pub enum BodyLayout {
    Atom(String),
    Array { array: Box<BodyLayout>, len: usize },
    Fields { fields: Vec<BodyField> },
}

#[derive(Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(deny_unknown_fields)]
pub struct BodyField {
    pub name: String,
    #[serde(rename = "type")]
    pub ty: BodyLayout,
}

impl BodyLayout {
    fn size(&self) -> Option<usize> {
        match self {
            Self::Atom(name) => Some(match name.as_str() {
                "unit" => 0,
                "u8" | "i8" | "wireBool" => 1,
                "u16" | "i16" => 2,
                "u32" | "i32" => 4,
                "u64" | "i64" => 8,
                "u128" | "i128" => 16,
                "address" => 32,
                _ => return None,
            }),
            Self::Array { array, len } => array.size()?.checked_mul(*len),
            Self::Fields { fields } => {
                let mut used = BTreeSet::new();
                let size = fields.iter().try_fold(0usize, |sum, field| {
                    if field.name.is_empty() || !used.insert(&field.name) {
                        return None;
                    }
                    sum.checked_add(field.ty.size()?)
                })?;
                // Named Hopper pods require a nonempty representation. Unit is a separate atom.
                (size > 0).then_some(size)
            }
        }
    }
}

impl AccountFacts {
    /// Return the contract steps, in consumer-to-origin preorder.
    pub fn get(&self, name: &str) -> Option<&[Step]> {
        self.0.get(name).map(Vec::as_slice)
    }

    /// Check body widths, state roles, index bounds and the shape of each input tree.
    pub fn validate(&self) -> Result<(), String> {
        for (name, steps) in &self.0 {
            if name.is_empty() || name == "__proto__" || steps.is_empty() {
                return Err(format!("invalid account fact {name:?}"));
            }
            // In reverse preorder both complete input subtrees are already available.
            let mut roots = Vec::<core::ops::Range<usize>>::new();
            for (index, step) in steps.iter().enumerate().rev() {
                let size = step.discriminator.len() + usize::from(step.body_size);
                if step.discriminator.is_empty()
                    || size > usize::from(u16::MAX)
                    || step
                        .body_layout
                        .as_ref()
                        .is_some_and(|layout| layout.size() != Some(usize::from(step.body_size)))
                    || (step.second_parent_offset.is_some() && step.parent.is_none())
                    || (step.same_origin.is_some()
                        && (step.same_origin != Some(true) || step.second_parent_offset.is_none()))
                {
                    return Err(format!("invalid step {index} of account fact {name}"));
                }
                let mut end = index + 1;
                if let Some(parent) = &step.parent {
                    let valid_offset = |offset: usize| {
                        offset >= step.discriminator.len()
                            && offset.checked_add(2).is_some_and(|end| end <= size)
                    };
                    if parent.history_role >= step.roles.len()
                        || !valid_offset(parent.index_offset)
                        || step.second_parent_offset.is_some_and(|other| {
                            !valid_offset(other) || other.abs_diff(parent.index_offset) < 2
                        })
                    {
                        return Err(format!(
                            "invalid parent of account fact {name} at step {index}"
                        ));
                    }
                    let missing = || format!("missing parent in account fact {name}");
                    let left = roots.pop().ok_or_else(missing)?;
                    end = left.end;
                    if step.second_parent_offset.is_some() {
                        let right = roots.pop().ok_or_else(missing)?;
                        end = right.end;
                        if step.same_origin == Some(true)
                            && (steps[left.start].parent.is_none()
                                || steps[left.start].second_parent_offset.is_some()
                                || steps[left] != steps[right])
                        {
                            return Err(format!(
                                "expected two matching review contracts at step {index} of {name}"
                            ));
                        }
                    }
                }
                roots.push(index..end);
            }
            if roots.len() != 1 {
                return Err(format!("unexpected steps in account fact {name}"));
            }
        }
        Ok(())
    }

    /// Emit the accountFacts object with stable contract-name ordering.
    pub fn serialized(&self) -> String {
        serde_json::to_string(self).expect("serializable account fact contracts")
    }
}

#[cfg(test)]
mod tests {
    use super::alloc::vec;
    use super::AccountFacts;
    use serde_json::json;

    #[test]
    fn portable_bodies_have_an_exact_width_and_unique_fields() {
        let program = [0u8; 32];
        let valid = |layout| {
            let facts = json!({"RULE":[{"program":program, "discriminator":[9],
                "roles":[], "bodySize":8, "bodyLayout":layout}]});
            serde_json::from_value::<AccountFacts>(facts)
                .unwrap()
                .validate()
                .is_ok()
        };
        assert!(valid(
            json!({"fields":[{"name":"a","type":{"array":"u16","len":4}}]})
        ));
        assert!(!valid(json!({"array":"u16","len":3})));
        assert!(!valid(json!({"array":"u128","len":usize::MAX})));
        assert!(!valid(json!("offset")));
        assert!(!valid(
            json!({"fields":[{"name":"a","type":"u32"},{"name":"a","type":"u32"}]})
        ));
    }

    #[test]
    fn require_a_signed_u16_and_a_history_account_for_each_parent() {
        let id = [0u8; 32];
        let leaf = json!({"program":id, "discriminator":[13], "bodySize":9, "roles":["state"]});
        let mut child = json!({"program":id, "discriminator":[4,5], "bodySize":3, "roles":["state"],
            "parent":{"historyRole":0,"indexOffset":3}});
        let valid = |steps| {
            serde_json::from_value::<AccountFacts>(json!({"DECISION":steps}))
                .unwrap()
                .validate()
                .is_ok()
        };
        assert!(valid(vec![child.clone(), leaf.clone()]));
        assert!(!valid(vec![child.clone()]));
        assert!(!valid(vec![leaf.clone(), leaf.clone()]));
        let mut join = child.clone();
        join["bodySize"] = json!(5);
        join["secondParentOffset"] = json!(5);
        assert!(valid(vec![
            join.clone(),
            child.clone(),
            leaf.clone(),
            leaf.clone()
        ]));
        assert!(!valid(vec![join.clone(), leaf.clone()]));
        let mut common = join.clone();
        common["sameOrigin"] = json!(true);
        assert!(valid(vec![
            common.clone(),
            child.clone(),
            leaf.clone(),
            child.clone(),
            leaf.clone()
        ]));
        let mut different_leaf = leaf.clone();
        different_leaf["discriminator"] = json!([42]);
        assert!(!valid(vec![
            common.clone(),
            child.clone(),
            leaf.clone(),
            child.clone(),
            different_leaf
        ]));
        assert!(!valid(vec![common, leaf.clone(), leaf.clone()]));
        for invalid in [0, 2, 3, 4, 6] {
            join["secondParentOffset"] = json!(invalid);
            assert!(!valid(vec![join.clone(), leaf.clone(), leaf.clone()]));
        }
        let mut orphan = leaf.clone();
        orphan["secondParentOffset"] = json!(2);
        assert!(!valid(vec![orphan, leaf.clone()]));
        for offset in [0, 1, 4, 5] {
            child["parent"]["indexOffset"] = json!(offset);
            assert!(!valid(vec![child.clone(), leaf.clone()]));
        }
        child["parent"] = json!({"historyRole":1, "indexOffset":2});
        assert!(!valid(vec![child, leaf]));
    }
}
