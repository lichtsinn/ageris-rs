// Copyright 2026 Mario Lichtsinn
// SPDX-License-Identifier: Apache-2.0

//! Policies: configs with methods, whose live objects the caller passes in. The values are those of Java's
//! `ConfigBindingsTest`, where the objects are bound with `@JacksonInject` instead.

use ageris::testing::InMemory;
use ageris::{Context, Error};
use serde::Deserialize;

/// Stands in for a live service, such as a pricing service.
trait Prices {
    fn base_price(&self) -> i32;
}

struct PriceSource {
    base_price: i32,
}

impl Prices for PriceSource {
    fn base_price(&self) -> i32 {
        self.base_price
    }
}

#[derive(Deserialize)]
struct DiscountPolicy {
    percent: i32,
}

impl DiscountPolicy {
    fn discounted_price(&self, prices: &impl Prices) -> i32 {
        prices.base_price() - prices.base_price() * self.percent / 100
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StrictDiscountPolicy {
    #[allow(dead_code)]
    percent: i32,
}

#[derive(Deserialize)]
struct FactoryPolicy {
    #[serde(rename = "basePrice")]
    base_price: i32,
}

impl FactoryPolicy {
    fn next_id(&self, region: &str, ids: &mut impl FnMut() -> String) -> String {
        format!("{region}-{}", ids())
    }

    fn new_source<S>(&self, factory: impl Fn(i32) -> S) -> S {
        factory(self.base_price)
    }
}

const DISCOUNT: &str = "io.github.lichtsinn.ageris.core.configs.DiscountConfig";

fn file(entry: &str) -> String {
    format!(r#"{{ "configs": {{ "{DISCOUNT}": {entry} }} }}"#)
}

#[test]
fn policy_uses_the_service_the_caller_passes() {
    let memory = InMemory::new();
    let configs = memory
        .configs()
        .register::<DiscountPolicy>(DISCOUNT)
        .unwrap();
    memory
        .load_configs(&file(
            r#"{ "value": { "percent": 25 }, "modifiers": { "type": "environment", "contexts": { "qa": { "value": { "percent": 50 } } } } }"#,
        ))
        .unwrap();
    let prices = PriceSource { base_price: 200 };

    let by_default = configs
        .get::<DiscountPolicy>(DISCOUNT, &Context::new())
        .unwrap();
    let in_qa = configs
        .get::<DiscountPolicy>(DISCOUNT, &Context::new().with("environment", "qa"))
        .unwrap();

    assert_eq!(by_default.percent, 25);
    assert_eq!(by_default.discounted_price(&prices), 150);
    assert_eq!(in_qa.discounted_price(&prices), 100);
}

#[test]
fn file_cannot_supply_the_service() {
    let content = file(r#"{ "value": { "percent": 25, "prices": { "basePrice": 1 } } }"#);

    // serde ignores the field: the service is still the one the caller passes.
    let memory = InMemory::new();
    let configs = memory
        .configs()
        .register::<DiscountPolicy>(DISCOUNT)
        .unwrap();
    memory.load_configs(&content).unwrap();
    let policy = configs
        .get::<DiscountPolicy>(DISCOUNT, &Context::new())
        .unwrap();
    assert_eq!(
        policy.discounted_price(&PriceSource { base_price: 200 }),
        150
    );

    // Java refuses the file; so does a policy that denies unknown fields.
    let strict = InMemory::new();
    strict
        .configs()
        .register::<StrictDiscountPolicy>(DISCOUNT)
        .unwrap();
    assert!(
        matches!(strict.load_configs(&content), Err(Error::Format(message)) if message.contains("prices"))
    );
}

#[test]
fn policy_takes_a_value_a_supplier_and_a_factory() {
    let memory = InMemory::new();
    let configs = memory
        .configs()
        .register::<FactoryPolicy>("factory")
        .unwrap();
    memory
        .load_configs(r#"{ "configs": { "factory": { "value": { "basePrice": 40 } } } }"#)
        .unwrap();
    let policy = configs
        .get::<FactoryPolicy>("factory", &Context::new())
        .unwrap();
    let mut counter = 0;
    let mut ids = || {
        counter += 1;
        format!("id{counter}")
    };

    assert_eq!(policy.next_id("eu", &mut ids), "eu-id1");
    assert_eq!(policy.next_id("eu", &mut ids), "eu-id2");
    let factory = |base_price| PriceSource { base_price };
    let first = policy.new_source(factory);
    let second = policy.new_source(factory);
    assert!(!std::ptr::eq(&first, &second));
    assert_eq!(first.base_price(), 40);
    assert_eq!(second.base_price(), 40);
}
