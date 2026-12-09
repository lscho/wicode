use super::Form;
use std::collections::BTreeMap;
use std::sync::Arc;
use winc_config::Json;

use super::schema::{Choice, Field};

const OPTIONS_PER_PAGE: usize = 3;

#[derive(Debug, Clone)]
pub(crate) struct Editor {
    pub(crate) form: Arc<Form>,
    pub(crate) step: usize,
    values: BTreeMap<String, Json>,
    drafts: BTreeMap<usize, String>,
    options_at: usize,
}

pub(in crate::app::agent) enum Next {
    Draft(String),
    Answer(String),
}

impl Editor {
    pub(super) fn new(form: Arc<Form>) -> Self {
        Self {
            values: form.defaults(false),
            form,
            step: 0,
            drafts: BTreeMap::new(),
            options_at: 0,
        }
    }

    pub(crate) fn field(&self) -> Option<&Field> {
        self.form.fields.get(self.step)
    }

    pub(in crate::app::agent) fn draft(&self) -> String {
        match self.field() {
            None => Json::Object(self.values.clone()).write(0),
            Some(field) => self
                .drafts
                .get(&self.step)
                .cloned()
                .or_else(|| self.values.get(&field.key).map(|value| field.draft(value)))
                .unwrap_or_default(),
        }
    }

    pub(in crate::app::agent) fn advance(&mut self, input: &str) -> Result<Next, String> {
        let Some(field) = self.field() else {
            return Ok(Next::Answer(self.form.payload(input)?.compact()));
        };
        let value = field.read(input)?;
        let key = field.key.clone();
        if let Some(value) = value {
            self.values.insert(key, value);
        } else {
            self.values.remove(&key);
        }
        self.drafts.remove(&self.step);
        self.step += 1;
        self.options_at = 0;
        Ok(Next::Draft(self.draft()))
    }

    pub(in crate::app::agent) fn back(&mut self, input: &str) -> Option<String> {
        let previous = self.step.checked_sub(1)?;
        if self.field().is_some() {
            self.drafts.insert(self.step, input.to_owned());
        } else if let Ok(Json::Object(values)) = self.form.payload(input) {
            self.values = values;
        }
        self.step = previous;
        self.options_at = 0;
        Some(self.draft())
    }

    pub(crate) fn options(&self) -> Vec<(usize, Choice)> {
        self.field().map_or_else(Vec::new, |field| {
            field
                .choices()
                .into_iter()
                .enumerate()
                .skip(self.options_at)
                .take(OPTIONS_PER_PAGE)
                .collect()
        })
    }

    pub(crate) fn has_option_pages(&self) -> bool {
        self.field()
            .is_some_and(|field| field.choices().len() > OPTIONS_PER_PAGE)
    }

    pub(in crate::app::agent) fn next_options(&mut self) {
        if let Some(field) = self.field() {
            let count = field.choices().len();
            let next = self.options_at + OPTIONS_PER_PAGE;
            self.options_at = if next < count { next } else { 0 };
        }
    }

    pub(in crate::app::agent) fn choose(&self, index: usize, input: &str) -> Option<String> {
        let field = self.field()?;
        let (_, choice) = self.options().into_iter().find(|(i, _)| *i == index)?;
        Some(field.choose(choice, input))
    }
}
