//! Hibernate 的延迟加载：集合（`AbstractPersistentCollection`）和实体代理（`HibernateProxy`）。
//!
//! 显示和展开只读字段，不调用方法，所以不会查询数据库：
//! - 已经加载的集合照常按元素展开，代理显示成它代理的实体；
//! - 还没加载的显示成 DAP 的 lazy 变量（`presentationHint.lazy`），客户端要值时才加载。
//!
//! 字段名在 Hibernate 5.6 和 6、7 里相同。

use crate::{
    evaluator::is_subtype,
    jdwp::{Value, Vm},
    variables::find_field,
};

const COLLECTIONS: &[&str] = &[
    // Hibernate 6 起
    "Lorg/hibernate/collection/spi/AbstractPersistentCollection;",
    // Hibernate 5
    "Lorg/hibernate/collection/internal/AbstractPersistentCollection;",
];
const PROXY: &str = "Lorg/hibernate/proxy/HibernateProxy;";
/// ByteBuddy 生成的代理类里保存 `LazyInitializer` 的字段
const INTERCEPTOR: &str = "$$_hibernate_interceptor";

pub(crate) enum Lazy {
    /// 持久化集合；加载过的按普通集合显示
    Collection { initialized: bool },
    /// 实体代理：`target` 是加载过的实体，`id` 是实体的标识
    Proxy {
        initializer: u64,
        target: Option<u64>,
        id: Value,
    },
}

/// 对象的实例字段 `name` 的值；没有这个字段时返回 `None`。
fn field(vm: &Vm, object: u64, class: u64, name: &str) -> anyhow::Result<Option<Value>> {
    let Some((_, field)) = find_field(vm, class, name)? else {
        return Ok(None);
    };
    if field.is_static() {
        return Ok(None);
    }
    Ok(vm.object_values(object, &[field.id])?.first().copied())
}

fn initialized(vm: &Vm, object: u64, class: u64) -> anyhow::Result<Option<bool>> {
    Ok(match field(vm, object, class, "initialized")? {
        Some(Value::Boolean(initialized)) => Some(initialized),
        _ => None,
    })
}

/// Hibernate 的集合或代理；别的对象（或者认不出字段的版本）返回 `None`。
pub(crate) fn classify(
    vm: &Vm,
    id: u64,
    class: u64,
    signature: &str,
) -> anyhow::Result<Option<Lazy>> {
    for collection in COLLECTIONS {
        if is_subtype(vm, class, signature, collection)? {
            return Ok(
                initialized(vm, id, class)?.map(|initialized| Lazy::Collection { initialized })
            );
        }
    }
    if !is_subtype(vm, class, signature, PROXY)? {
        return Ok(None);
    }
    let Some(initializer) = field(vm, id, class, INTERCEPTOR)?.and_then(|v| v.object_id()) else {
        return Ok(None);
    };
    let initializer_class = vm.object_type(initializer)?;
    let Some(initialized) = initialized(vm, initializer, initializer_class)? else {
        return Ok(None);
    };
    let target = match initialized {
        true => field(vm, initializer, initializer_class, "target")?.and_then(|v| v.object_id()),
        false => None,
    };
    let id = field(vm, initializer, initializer_class, "id")?.unwrap_or(Value::Object {
        tag: crate::jdwp::tag::OBJECT,
        id: 0,
    });
    Ok(Some(Lazy::Proxy {
        initializer,
        target,
        id,
    }))
}
