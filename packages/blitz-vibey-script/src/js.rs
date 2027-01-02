//! The JavaScript engine API used by the rest of this crate.
//!
//! This is the only module which names an engine. It wraps the `js_engine` traits in
//! types which can be created without a [`Context`]: primitives and errors stay Rust
//! values until they are handed to the engine.

use std::any::{Any, TypeId};
use std::borrow::Cow;

use js_engine::{EcmascriptHost, ExecutionContext, JsTypes};

#[cfg(all(feature = "boa", feature = "quickjs"))]
compile_error!("enable only one of the `boa` and `quickjs` features");
#[cfg(not(any(feature = "boa", feature = "quickjs")))]
compile_error!("enable either the `boa` or the `quickjs` feature");

#[cfg(feature = "boa")]
#[path = "js/boa.rs"]
mod engine;
#[cfg(feature = "quickjs")]
#[path = "js/quickjs.rs"]
mod engine;

use engine::Types;
pub(crate) use engine::{Context, ModuleLoader, new_context};

pub(crate) type EngineValue = <Types as JsTypes>::JsValue;
type EngineObject = <Types as JsTypes>::JsObject;
type EngineKey = <Types as JsTypes>::PropertyKey;

pub(crate) type JsResult<T> = Result<T, JsError>;
pub(crate) type NativeFnPtr = fn(&JsValue, &[JsValue], &mut Context) -> JsResult<JsValue>;

pub(crate) mod object {
    pub(crate) use super::{JsObject, ObjectInitializer};
    pub(crate) mod builtins {
        pub(crate) use super::super::JsArray;
    }
}
pub(crate) mod property {
    pub(crate) use super::{Attribute, PropertyDescriptor, PropertyKey};
}
pub(crate) mod value {
    pub(crate) use super::JsValue;
}

// === Strings and property keys ===

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct JsString(Cow<'static, str>);

impl JsString {
    pub const fn from_static(s: &'static str) -> Self {
        Self(Cow::Borrowed(s))
    }
    pub fn to_std_string_lossy(&self) -> String {
        self.0.to_string()
    }
}
impl From<&str> for JsString {
    fn from(s: &str) -> Self {
        Self(Cow::Owned(s.to_string()))
    }
}
impl From<String> for JsString {
    fn from(s: String) -> Self {
        Self(Cow::Owned(s))
    }
}

macro_rules! js_string {
    ($s:expr) => {
        $crate::js::JsString::from_static($s)
    };
}
pub(crate) use js_string;

#[derive(Clone)]
pub(crate) enum PropertyKey {
    Name(JsString),
    Index(u32),
}
impl From<JsString> for PropertyKey {
    fn from(name: JsString) -> Self {
        Self::Name(name)
    }
}
impl From<u32> for PropertyKey {
    fn from(index: u32) -> Self {
        Self::Index(index)
    }
}
impl PropertyKey {
    fn to_engine(&self, context: &Context) -> EngineKey {
        match self {
            Self::Name(name) => context.property_key_from_str(&name.0),
            Self::Index(index) => context.property_key_from_index(*index),
        }
    }
}

// === Values ===

#[derive(Clone, Default)]
pub(crate) enum JsValue {
    #[default]
    Undefined,
    Null,
    Bool(bool),
    Number(f64),
    String(JsString),
    Object(JsObject),
    /// A string, symbol or bigint created by script.
    Engine(EngineValue),
}

impl JsValue {
    pub const fn undefined() -> Self {
        Self::Undefined
    }
    pub const fn null() -> Self {
        Self::Null
    }

    pub(crate) fn from_engine(value: EngineValue) -> Self {
        if let Some(object) = Types::value_as_object(&value) {
            Self::Object(JsObject(object))
        } else if Types::value_is_undefined(&value) {
            Self::Undefined
        } else if Types::value_is_null(&value) {
            Self::Null
        } else if let Some(b) = Types::value_as_bool(&value) {
            Self::Bool(b)
        } else if let Some(n) = Types::value_as_number(&value) {
            Self::Number(n)
        } else {
            Self::Engine(value)
        }
    }

    pub(crate) fn to_engine(&self, context: &mut Context) -> EngineValue {
        match self {
            Self::Undefined => context.value_undefined(),
            Self::Null => context.value_null(),
            Self::Bool(b) => context.value_from_bool(*b),
            Self::Number(n) => context.value_from_number(*n),
            Self::String(s) => {
                let s = context.js_string_from_str(&s.0);
                context.value_from_string(s)
            }
            Self::Object(object) => Types::value_from_object(object.0.clone()),
            Self::Engine(value) => value.clone(),
        }
    }

    pub fn as_object(&self) -> Option<JsObject> {
        match self {
            Self::Object(object) => Some(object.clone()),
            _ => None,
        }
    }
    pub fn is_object(&self) -> bool {
        matches!(self, Self::Object(_))
    }
    pub fn is_null(&self) -> bool {
        matches!(self, Self::Null)
    }
    pub fn is_undefined(&self) -> bool {
        matches!(self, Self::Undefined)
    }
    pub fn is_null_or_undefined(&self) -> bool {
        matches!(self, Self::Null | Self::Undefined)
    }
    pub fn is_string(&self) -> bool {
        match self {
            Self::String(_) => true,
            Self::Engine(value) => Types::value_as_string(value).is_some(),
            _ => false,
        }
    }

    pub fn to_boolean(&self, context: &Context) -> bool {
        match self {
            Self::Undefined | Self::Null => false,
            Self::Bool(b) => *b,
            Self::Number(n) => *n != 0.0 && !n.is_nan(),
            Self::String(s) => !s.0.is_empty(),
            Self::Object(_) => true,
            Self::Engine(value) => ExecutionContext::to_boolean(context, value),
        }
    }

    pub fn to_number(&self, context: &mut Context) -> JsResult<f64> {
        if let Self::Number(n) = self {
            return Ok(*n);
        }
        let value = self.to_engine(context);
        ExecutionContext::to_number(context, value).map_err(JsError::from_engine)
    }

    pub fn to_u32(&self, context: &mut Context) -> JsResult<u32> {
        let value = self.to_engine(context);
        ExecutionContext::to_uint32(context, value).map_err(JsError::from_engine)
    }

    pub fn to_string(&self, context: &mut Context) -> JsResult<JsString> {
        if let Self::String(s) = self {
            return Ok(s.clone());
        }
        let value = self.to_engine(context);
        let string =
            ExecutionContext::to_js_string(context, value).map_err(JsError::from_engine)?;
        // Not `to_rust_string`, which turns lone surrogates into escape sequences on Boa
        let units = context.js_string_to_utf16(&string);
        Ok(String::from_utf16_lossy(&units).into())
    }
}

macro_rules! number_from {
    ($($ty:ty)*) => {$(
        impl From<$ty> for JsValue {
            fn from(n: $ty) -> Self {
                Self::Number(n as f64)
            }
        }
    )*};
}
number_from!(u8 u16 u32 i32 usize f32 f64);

impl From<bool> for JsValue {
    fn from(b: bool) -> Self {
        Self::Bool(b)
    }
}
impl From<JsString> for JsValue {
    fn from(s: JsString) -> Self {
        Self::String(s)
    }
}
impl From<JsObject> for JsValue {
    fn from(object: JsObject) -> Self {
        Self::Object(object)
    }
}
impl From<JsArray> for JsValue {
    fn from(array: JsArray) -> Self {
        Self::Object(array.0)
    }
}

// === Errors ===

#[derive(Clone, Copy)]
enum ErrorKind {
    Error,
    Type,
    Syntax,
}

pub(crate) struct JsNativeError {
    kind: ErrorKind,
    message: String,
}

impl JsNativeError {
    fn new(kind: ErrorKind) -> Self {
        Self {
            kind,
            message: String::new(),
        }
    }
    pub fn error() -> Self {
        Self::new(ErrorKind::Error)
    }
    pub fn typ() -> Self {
        Self::new(ErrorKind::Type)
    }
    pub fn syntax() -> Self {
        Self::new(ErrorKind::Syntax)
    }
    pub fn with_message(mut self, message: impl Into<String>) -> Self {
        self.message = message.into();
        self
    }
}

pub(crate) enum JsError {
    Value(JsValue),
    Native(JsNativeError),
    /// An error which script cannot catch, such as an exceeded runtime limit
    #[cfg_attr(not(feature = "boa"), allow(dead_code))]
    Uncatchable(String),
}

impl std::fmt::Debug for JsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Value(_) => f.write_str("a JavaScript exception"),
            Self::Native(error) => f.write_str(&error.message),
            Self::Uncatchable(message) => f.write_str(message),
        }
    }
}

impl From<JsNativeError> for JsError {
    fn from(error: JsNativeError) -> Self {
        Self::Native(error)
    }
}

impl JsError {
    pub fn from_opaque(value: JsValue) -> Self {
        Self::Value(value)
    }
    pub(crate) fn from_engine(value: EngineValue) -> Self {
        Self::Value(JsValue::from_engine(value))
    }

    /// The thrown JavaScript value
    pub fn to_value(&self, context: &mut Context) -> JsValue {
        let error = match self {
            Self::Value(value) => return value.clone(),
            Self::Native(error) => error,
            Self::Uncatchable(message) => return JsString::from(message.as_str()).into(),
        };
        JsValue::from_engine(match error.kind {
            ErrorKind::Type => context.new_type_error(&error.message),
            ErrorKind::Syntax => context.new_syntax_error(&error.message),
            ErrorKind::Error => {
                let constructor = context.get_global("Error").as_object();
                let message = JsValue::from(JsString::from(error.message.as_str()));
                match constructor.map(|c| c.construct(&[message], None, context)) {
                    Some(Ok(error)) => error.into_engine_value(),
                    _ => context.new_type_error(&error.message),
                }
            }
        })
    }

    /// The text to report for an uncaught error
    pub fn describe(&self, context: &mut Context) -> String {
        let value = self.to_value(context);
        match value.to_string(context) {
            Ok(text) => text.to_std_string_lossy(),
            Err(_) => "an error that cannot be converted to a string".to_string(),
        }
    }
}

// === Objects ===

#[derive(Clone, PartialEq)]
pub(crate) struct JsObject(EngineObject);

impl JsObject {
    fn into_engine_value(self) -> EngineValue {
        Types::value_from_object(self.0)
    }

    pub fn with_object_proto(context: &mut Context) -> Self {
        Self(context.create_plain_object(None))
    }

    /// Create an object carrying native `data`, which must not contain engine handles.
    pub fn from_proto_and_data<D: Any>(
        proto: Option<JsObject>,
        data: D,
        context: &mut Context,
    ) -> Self {
        let proto = proto.map(|proto| proto.0).unwrap_or_else(|| {
            let realm = context.current_realm();
            context.realm_intrinsics(&realm).object_prototype
        });
        Self(context.create_object_with_any(proto, Box::new(data)))
    }

    /// Read the native data attached to this object, if it has type `D`.
    pub fn with_data<D: Any, R>(&self, context: &Context, f: impl FnOnce(&D) -> R) -> Option<R> {
        let data = context.with_object_any(&self.0)?;
        data.downcast_ref::<D>().map(f)
    }

    pub fn is_callable(&self) -> bool {
        Types::object_as_function(&self.0).is_some()
    }
    pub fn is_constructor(&self) -> bool {
        Types::object_as_constructor(&self.0).is_some()
    }
    pub fn equals(a: &Self, b: &Self) -> bool {
        a == b
    }

    pub fn get(&self, key: impl Into<PropertyKey>, context: &mut Context) -> JsResult<JsValue> {
        let result = match key.into() {
            PropertyKey::Name(name) => EcmascriptHost::get(context, &self.0, &name.0),
            PropertyKey::Index(index) => EcmascriptHost::get(context, &self.0, &index.to_string()),
        };
        result
            .map(JsValue::from_engine)
            .map_err(JsError::from_engine)
    }

    pub fn set(
        &self,
        key: impl Into<PropertyKey>,
        value: impl Into<JsValue>,
        throw: bool,
        context: &mut Context,
    ) -> JsResult<()> {
        let key = key.into().to_engine(context);
        let value = value.into().to_engine(context);
        ExecutionContext::set(context, self.0.clone(), key, value, throw)
            .map_err(JsError::from_engine)
    }

    pub fn has_own_property(&self, key: PropertyKey, context: &mut Context) -> JsResult<bool> {
        let key = key.to_engine(context);
        ExecutionContext::has_own_property(context, self.0.clone(), key)
            .map_err(JsError::from_engine)
    }

    pub fn define_property_or_throw(
        &self,
        key: PropertyKey,
        descriptor: PropertyDescriptor,
        context: &mut Context,
    ) -> JsResult<()> {
        let key = key.to_engine(context);
        let function = |object: Option<JsObject>| {
            object.and_then(|object| Types::object_as_function(&object.0))
        };
        let descriptor = js_engine::PropertyDescriptor {
            value: descriptor.value.map(|value| value.to_engine(context)),
            writable: descriptor.writable,
            get: function(descriptor.get),
            set: function(descriptor.set),
            enumerable: Some(descriptor.enumerable),
            configurable: Some(descriptor.configurable),
        };
        ExecutionContext::define_property_or_throw(context, self.0.clone(), key, descriptor)
            .map_err(JsError::from_engine)
    }

    pub fn set_prototype(&self, proto: Option<JsObject>, context: &mut Context) {
        let _ = ExecutionContext::set_prototype(context, self.0.clone(), proto.map(|p| p.0));
    }

    pub fn call(
        &self,
        this: &JsValue,
        args: &[JsValue],
        context: &mut Context,
    ) -> JsResult<JsValue> {
        let this = this.to_engine(context);
        let args: Vec<EngineValue> = args.iter().map(|arg| arg.to_engine(context)).collect();
        EcmascriptHost::call(context, &self.0, &this, &args)
            .map(JsValue::from_engine)
            .map_err(JsError::from_engine)
    }

    pub fn construct(
        &self,
        args: &[JsValue],
        new_target: Option<&JsObject>,
        context: &mut Context,
    ) -> JsResult<JsObject> {
        let constructor = |object: &JsObject| {
            Types::object_as_constructor(&object.0).ok_or_else(|| {
                JsError::from(JsNativeError::typ().with_message("not a constructor"))
            })
        };
        let new_target = new_target.map(constructor).transpose()?;
        let args: Vec<EngineValue> = args.iter().map(|arg| arg.to_engine(context)).collect();
        ExecutionContext::construct(context, constructor(self)?, &args, new_target)
            .map(JsObject)
            .map_err(JsError::from_engine)
    }
}

pub(crate) struct JsArray(JsObject);

impl JsArray {
    pub fn new(context: &mut Context) -> JsResult<Self> {
        Ok(Self::from_iter(std::iter::empty(), context))
    }
    pub fn from_iter(items: impl IntoIterator<Item = JsValue>, context: &mut Context) -> Self {
        let array = context.create_empty_array();
        for item in items {
            let item = item.to_engine(context);
            // A new array has no setters or frozen properties to throw
            let _ = context.array_push(&array, item);
        }
        Self(JsObject(array))
    }
    pub fn from_object(object: JsObject) -> JsResult<Self> {
        Ok(Self(object))
    }
    pub fn length(&self, context: &mut Context) -> JsResult<u32> {
        self.0.get(js_string!("length"), context)?.to_u32(context)
    }
    pub fn get(&self, index: u32, context: &mut Context) -> JsResult<JsValue> {
        self.0.get(index, context)
    }
}

impl std::ops::Deref for JsArray {
    type Target = JsObject;
    fn deref(&self) -> &JsObject {
        &self.0
    }
}
impl From<JsArray> for JsObject {
    fn from(array: JsArray) -> Self {
        array.0
    }
}

#[derive(Default)]
pub(crate) struct PropertyDescriptor {
    value: Option<JsValue>,
    writable: Option<bool>,
    get: Option<JsObject>,
    set: Option<JsObject>,
    enumerable: bool,
    configurable: bool,
}

impl PropertyDescriptor {
    pub fn builder() -> Self {
        Self::default()
    }
    pub fn value(mut self, value: impl Into<JsValue>) -> Self {
        self.value = Some(value.into());
        self
    }
    pub fn writable(mut self, writable: bool) -> Self {
        self.writable = Some(writable);
        self
    }
    pub fn get(mut self, getter: JsObject) -> Self {
        self.get = Some(getter);
        self
    }
    pub fn set(mut self, setter: JsObject) -> Self {
        self.set = Some(setter);
        self
    }
    pub fn enumerable(mut self, enumerable: bool) -> Self {
        self.enumerable = enumerable;
        self
    }
    pub fn configurable(mut self, configurable: bool) -> Self {
        self.configurable = configurable;
        self
    }
    pub fn build(self) -> Self {
        self
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Attribute {
    writable: bool,
    enumerable: bool,
    configurable: bool,
}

impl Attribute {
    pub const WRITABLE: Self = Self {
        writable: true,
        enumerable: false,
        configurable: false,
    };
    pub const CONFIGURABLE: Self = Self {
        writable: false,
        enumerable: false,
        configurable: true,
    };
    pub const fn all() -> Self {
        Self {
            writable: true,
            enumerable: true,
            configurable: true,
        }
    }
    pub const fn union(self, other: Self) -> Self {
        Self {
            writable: self.writable || other.writable,
            enumerable: self.enumerable || other.enumerable,
            configurable: self.configurable || other.configurable,
        }
    }
}

/// Builds a plain object
pub(crate) struct ObjectInitializer<'a> {
    object: JsObject,
    context: &'a mut Context,
}

impl<'a> ObjectInitializer<'a> {
    pub fn new(context: &'a mut Context) -> Self {
        Self {
            object: JsObject::with_object_proto(context),
            context,
        }
    }
    pub fn property(
        &mut self,
        key: impl Into<PropertyKey>,
        value: impl Into<JsValue>,
        attribute: Attribute,
    ) -> &mut Self {
        let descriptor = PropertyDescriptor::builder()
            .value(value)
            .writable(attribute.writable)
            .enumerable(attribute.enumerable)
            .configurable(attribute.configurable);
        self.object
            .define_property_or_throw(key.into(), descriptor, self.context)
            .expect("failed to initialise object property");
        self
    }
    pub fn function(&mut self, body: NativeFnPtr, name: JsString, length: usize) -> &mut Self {
        let function = native_function(name.clone(), length, body, self.context);
        let attribute = Attribute::WRITABLE.union(Attribute::CONFIGURABLE);
        self.property(name, function, attribute)
    }
    pub fn build(&mut self) -> JsObject {
        self.object.clone()
    }
}

// === Functions ===

/// Create a function object which calls `body`. `body` must not capture engine handles.
pub(crate) fn native_function(
    name: JsString,
    length: usize,
    body: impl Fn(&JsValue, &[JsValue], &mut Context) -> JsResult<JsValue> + 'static,
    context: &mut Context,
) -> JsObject {
    let name = context.property_key_from_str(&name.0);
    let function = context.create_builtin_fn(
        Box::new(move |args, this, ec| {
            let context = ec
                .as_any_mut()
                .downcast_mut::<Context>()
                .expect("the execution context belongs to the configured engine");
            let this = JsValue::from_engine(this);
            let args: Vec<JsValue> = args.iter().cloned().map(JsValue::from_engine).collect();
            match body(&this, &args, context) {
                Ok(value) => Ok(value.to_engine(context)),
                Err(error) => {
                    let error = error.to_value(context);
                    Err(error.to_engine(context))
                }
            }
        }),
        length as u32,
        name,
    );
    JsObject(Types::object_from_function(function))
}

/// The parts of the engine's context used by bindings
pub(crate) trait ContextExt {
    fn global_object(&self) -> JsObject;
    fn get_global(&mut self, name: &'static str) -> JsValue;
    fn insert_data<D: Any>(&mut self, data: D);
    fn get_data<D: Any>(&self) -> Option<&D>;
    fn evaluate(&mut self, source: &str) -> JsResult<JsValue>;
    fn run_microtasks(&mut self) -> JsResult<()>;
}

impl ContextExt for Context {
    fn global_object(&self) -> JsObject {
        JsObject(ExecutionContext::global_object(self))
    }
    fn get_global(&mut self, name: &'static str) -> JsValue {
        ContextExt::global_object(self)
            .get(JsString::from_static(name), self)
            .unwrap_or_default()
    }
    fn insert_data<D: Any>(&mut self, data: D) {
        self.store_host_any(TypeId::of::<D>(), Box::new(data));
    }
    fn get_data<D: Any>(&self) -> Option<&D> {
        self.get_host_any(&TypeId::of::<D>())?.downcast_ref()
    }
    fn evaluate(&mut self, source: &str) -> JsResult<JsValue> {
        engine::evaluate(self, source)
    }
    fn run_microtasks(&mut self) -> JsResult<()> {
        self.perform_a_microtask_checkpoint()
            .map_err(JsError::from_engine)
    }
}
