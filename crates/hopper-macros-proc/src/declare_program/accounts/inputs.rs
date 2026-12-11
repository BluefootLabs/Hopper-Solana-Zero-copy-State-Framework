//! Borrowed instruction inputs selected from an Anchor IDL.
//!
//! An argument of fixed size, a string, bytes, a vector of fixed-size
//! values and an option of any of them are read as an account's fields are:
//! by value or as a reference into the instruction bytes.
//!
//! An argument that varies in length some other way gets a view generated
//! in `views`. A struct that holds a string is a struct with a `&str` in
//! it. An enum whose variants carry values is a Rust enum with the same
//! variants. A vector of either, or of strings, is a `BorshSeq`: checked
//! once when the arguments are read, then read in order. Nothing is copied
//! and nothing is allocated.
use super::*;
use crate::declare_program::snake_to_pascal;

/// The instructions `decode { .. }` selects.
pub(in crate::declare_program) enum Selection {
    /// The ones named. One that cannot be decoded is a compile error.
    Named(Vec<Ident>),
    /// `decode { * }`: every instruction of the IDL. One that cannot be
    /// decoded hands over its argument bytes as they were sent.
    All(proc_macro2::Span),
    /// Require a checked decoder for every instruction, including future additions.
    AllChecked(proc_macro2::Span),
}

impl Selection {
    pub(in crate::declare_program) fn is_empty(&self) -> bool {
        matches!(self, Self::Named(names) if names.is_empty())
    }
}

/// The views the selected decoders need: one for each struct or enum of
/// varying length that an argument holds.
#[derive(Default)]
struct Views {
    /// The finished views, in the order they were finished.
    done: Vec<(String, bool, TokenStream)>,
    /// The types being worked out, each with how many vectors enclosed it
    /// when it was entered.
    building: Vec<(String, usize)>,
    /// The types that have no view.
    refused: BTreeSet<String>,
    /// How many vectors enclose the type now being worked out.
    behind: usize,
    /// The structs of fixed size read as the elements of a `BorshSeq`.
    pods: BTreeMap<String, TokenStream>,
}

/// One argument or field: its type, the expression that reads it from
/// `reader`, and whether it borrows the bytes.
type Input = (TokenStream, TokenStream, bool);

pub(in crate::declare_program) fn generate(
    idl: &Value,
    selection: &Selection,
) -> syn::Result<TokenStream> {
    let reader = Reader::new(
        idl["types"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default(),
    );
    let instructions: Vec<&Value> = idl["instructions"]
        .as_array()
        .into_iter()
        .flatten()
        .collect();
    let named = |ix: &&Value| ix["name"].as_str().map(camel_to_snake);
    let selected: Vec<(Ident, &Value)> = match selection {
        Selection::Named(names) => {
            let mut found = Vec::new();
            for name in names {
                let written = name.to_string();
                let ix = instructions
                    .iter()
                    .find(|ix| named(ix).is_some_and(|s| s == written))
                    .ok_or_else(|| {
                        syn::Error::new(
                            name.span(),
                            format!("Anchor IDL has no instruction `{name}`"),
                        )
                    })?;
                found.push((name.clone(), *ix));
            }
            found
        }
        Selection::All(span) | Selection::AllChecked(span) => {
            let mut found = Vec::new();
            for ix in &instructions {
                let name = named(ix).and_then(|name| ident(&name)).ok_or_else(|| {
                    syn::Error::new(*span, "an IDL instruction has no usable name")
                })?;
                found.push((Ident::new(&name.to_string(), *span), *ix));
            }
            found
        }
    };
    let all = matches!(selection, Selection::All(_) | Selection::AllChecked(_));
    let mut views = Views::default();
    let mut seen = BTreeSet::new();
    let mut items = Vec::new();
    for (name, ix) in &selected {
        let written = name.to_string();
        let ty = format_ident!("{}", snake_to_pascal(&written));
        if !seen.insert(ty.to_string()) {
            return Err(syn::Error::new(
                name.span(),
                format!("decoder for `{name}` selected twice"),
            ));
        }
        let args = ix["args"]
            .as_array()
            .ok_or_else(|| syn::Error::new(name.span(), "missing IDL argument list"))?;
        let mut fields = Vec::new();
        let mut reads = Vec::new();
        let mut names = BTreeSet::new();
        let mut borrows = false;
        let mut undecoded = None;
        for arg in args {
            let field = arg["name"]
                .as_str()
                .and_then(|s| ident(&field_name(&camel_to_snake(s))))
                .ok_or_else(|| syn::Error::new(name.span(), "expected a named Anchor argument"))?;
            if !names.insert(field.to_string()) {
                return Err(syn::Error::new(
                    name.span(),
                    format!("duplicate input field `{name}.{field}`"),
                ));
            }
            let Some((ty, value, borrowed)) = reader.input_of(&arg["type"], 0, &mut views) else {
                if matches!(selection, Selection::All(_)) {
                    undecoded = Some((field, spelled(&arg["type"])));
                    break;
                }
                return Err(syn::Error::new(name.span(), format!(
                    "cannot generate a checked decoder for `{name}.{field}` of type {}; use a custom parse_tail for this instruction",
                    spelled(&arg["type"]),
                )));
            };
            borrows |= borrowed;
            fields.push(quote!(pub #field: #ty));
            reads.push(quote!(#field: #value));
        }
        if let Some((field, spelled)) = undecoded {
            let summary = format!(
                " The arguments of `{written}` as they were sent. `{field}` is a `{spelled}`, \
                 which has no generated decoder, so nothing here is read or checked."
            );
            items.push(quote! {
                #[doc = #summary]
                pub struct #ty<'a> { pub undecoded: &'a [u8] }
                impl<'a> #ty<'a> {
                    /// Hand over the bytes after the instruction discriminator.
                    #[inline]
                    pub fn parse(bytes: &'a [u8]) -> ::core::result::Result<Self, ::hopper::__runtime::ProgramError> {
                        ::core::result::Result::Ok(Self { undecoded: bytes })
                    }
                }
            });
            continue;
        }
        let generic = borrows.then(|| quote!(<'a>));
        let input = if borrows {
            quote!(&'a [u8])
        } else {
            quote!(&[u8])
        };
        let bytes = if args.is_empty() {
            quote!(_bytes)
        } else {
            quote!(bytes)
        };
        let start = (!args.is_empty())
            .then(|| quote!(let mut reader = ::hopper::__runtime::BorshReader::new(bytes);));
        items.push(quote! {
            pub struct #ty #generic { #(#fields,)* }
            impl #generic #ty #generic {
                /// Read the arguments after the instruction discriminator. Anchor accepts trailing bytes.
                #[inline]
                pub fn parse(#bytes: #input) -> ::core::result::Result<Self, ::hopper::__runtime::ProgramError> {
                    #start
                    ::core::result::Result::Ok(Self { #(#reads,)* })
                }
            }
        });
    }
    // A stored account may never appear as an instruction argument. Build
    // its view from its own declared wire format and reuse the same reader.
    if all {
        for account in idl["accounts"].as_array().into_iter().flatten() {
            let Some(name) = account["name"].as_str() else {
                continue;
            };
            let Some(def) = reader.def(name) else {
                continue;
            };
            if account.get("type").is_some()
                || Reader::own_context(def) != Some(Context::Borsh)
                || def["type"]["kind"] != "struct"
            {
                continue;
            }
            let Some((ty, true)) = reader.view_of(name, 0, &mut views) else {
                continue;
            };
            let account = ident(name).unwrap();
            items.push(quote! {
                impl<'a> #ty {
                    /// Read the complete Borsh body. Fields borrow from the
                    /// account, and spare capacity after the body is accepted.
                    #[inline]
                    pub fn from_account(account: &'a super::accounts::#account)
                        -> ::core::result::Result<Self, ::hopper::__runtime::ProgramError> {
                        let body = &account.as_bytes()[super::accounts::#account::DISCRIMINATOR.len()..];
                        ::hopper::__runtime::BorshReader::new(body).view::<Self>()
                    }
                }
            });
        }
    }
    let view_items: Vec<&TokenStream> = views.done.iter().map(|(_, _, item)| item).collect();
    let pod_items: Vec<&TokenStream> = views.pods.values().collect();
    let views_module = (!view_items.is_empty() || !pod_items.is_empty()).then(|| {
        quote! {
            /// The structs and enums of varying length that a decoded
            /// argument holds, each borrowed from the instruction bytes.
            ///
            /// A string is a `&str`, a vector of fixed-size values a
            /// slice, and a vector of anything else a `BorshSeq`, which
            /// was checked when the arguments were read and is read again
            /// in order by `iter`. Nothing is copied.
            pub mod views {
                #( #view_items )*
                #( #pod_items )*
            }
        }
    });
    Ok(quote! {
        #views_module
        /// Checked, allocation-free decoders for the selected Anchor instruction bodies.
        pub mod inputs { #(#items)* }
    })
}

impl Reader<'_> {
    /// How an argument or a field of IDL type `ty` is read, when it has a
    /// checked decoder.
    fn input_of(&self, ty: &Value, depth: usize, views: &mut Views) -> Option<Input> {
        if depth > MAX_DEPTH {
            return None;
        }
        // What is read in place keeps that form.
        if let Some(found) = self
            .read_of(ty, depth)
            .and_then(|read| self.checked_input(&read))
        {
            return Some(found);
        }
        // A float is kept by value, and Borsh's refusal of a NaN with it.
        // An integer wider than any Rust has is its 32 little-endian bytes.
        match ty.as_str() {
            Some("f32") => return Some((quote!(f32), quote!(reader.f32()?), false)),
            Some("f64") => return Some((quote!(f64), quote!(reader.f64()?), false)),
            Some("u256" | "i256") => {
                return Some((
                    quote!(&'a [u8; 32]),
                    quote!(reader.view::<&'a [u8; 32]>()?),
                    true,
                ));
            }
            _ => {}
        }
        if let Some(inner) = ty.get("option") {
            let (ty, value, borrows) = self.input_of(inner, depth + 1, views)?;
            return Some((
                quote!(::core::option::Option<#ty>),
                quote!(if reader.option()? { ::core::option::Option::Some(#value) } else { ::core::option::Option::None }),
                borrows,
            ));
        }
        if let Some(element) = ty.get("vec") {
            let element = self.element_of(element, depth + 1, views)?;
            return Some((
                quote!(::hopper::__runtime::BorshSeq<'a, #element>),
                quote!(reader.seq::<#element>()?),
                true,
            ));
        }
        if let Some([element, count]) = ty.get("array").and_then(Value::as_array).map(Vec::as_slice)
        {
            let count = usize::try_from(count.as_u64()?).ok()?;
            let element = self.element_of(element, depth + 1, views)?;
            return Some((
                quote!(::hopper::__runtime::BorshSeq<'a, #element>),
                quote!(reader.run::<#element>(#count)?),
                true,
            ));
        }
        let (name, false) = defined(ty)? else {
            return None;
        };
        let body = &self.def(name)?["type"];
        if body.get("kind").and_then(Value::as_str) == Some("type") {
            return self.input_of(body.get("alias")?, depth + 1, views);
        }
        let (ty, borrows) = self.view_of(name, depth, views)?;
        Some((quote!(#ty), quote!(reader.view::<#ty>()?), borrows))
    }

    /// The type an element of a vector of IDL type `ty` is read as, when
    /// the vector is a `BorshSeq`.
    fn element_of(&self, ty: &Value, depth: usize, views: &mut Views) -> Option<TokenStream> {
        // An element that can take no bytes would let a count alone
        // decide how long the walk runs.
        if depth > MAX_DEPTH || !self.type_advances(ty, depth) {
            return None;
        }
        if let Some(fixed) = self.fixed_of(ty, Context::Borsh, depth) {
            let in_place = match &fixed.overlay {
                Overlay::U8 => Some(quote!(u8)),
                Overlay::I8 => Some(quote!(i8)),
                Overlay::Int { native, .. } => {
                    let native = format_ident!("{}", native);
                    Some(quote!(#native))
                }
                Overlay::Bool => Some(quote!(bool)),
                Overlay::Key => Some(quote!(&'a ::hopper::__runtime::Address)),
                Overlay::Array(element, count) if element.overlay == Overlay::U8 => {
                    Some(quote!(&'a [u8; #count]))
                }
                Overlay::Struct(name) => 'pod: {
                    let Some(check) = self.invalid_overlay(&fixed, quote!(value), None) else {
                        break 'pod None;
                    };
                    let ty = Self::overlay_type(&fixed);
                    let size = fixed.size;
                    views.pods.entry(name.clone()).or_insert_with(|| {
                        let plain = check.is_none().then(|| quote! {
                            const IS_PLAIN: bool = true;
                        });
                        let refuse = check.map(|check| {
                            quote! {
                                if #check {
                                    return ::core::result::Result::Err(
                                        ::hopper::__runtime::ProgramError::InvalidAccountData,
                                    );
                                }
                            }
                        });
                        quote! {
                            impl<'a> ::hopper::__runtime::BorshView<'a> for &'a #ty {
                                const MIN_LEN: usize = #size;
                                #plain

                                #[inline(always)]
                                fn read(
                                    reader: &mut ::hopper::__runtime::BorshReader<'a>,
                                ) -> ::core::result::Result<Self, ::hopper::__runtime::ProgramError> {
                                    let value = reader.pod::<#ty>()?;
                                    #refuse
                                    ::core::result::Result::Ok(value)
                                }
                            }
                        }
                    });
                    Some(quote!(&'a #ty))
                }
                // An enum's index, a float and an array of anything wider
                // than a byte have no type in place that holds their check.
                // They are read by value below, and so is a struct that
                // holds one.
                Overlay::Enum(_)
                | Overlay::Float(_)
                | Overlay::WideInt
                | Overlay::Raw
                | Overlay::Array(..) => None,
            };
            if in_place.is_some() {
                return in_place;
            }
        }
        match ty.as_str() {
            Some("string") => return Some(quote!(&'a str)),
            Some("bytes") => return Some(quote!(&'a [u8])),
            Some("f32") => return Some(quote!(f32)),
            Some("f64") => return Some(quote!(f64)),
            Some("u256" | "i256") => return Some(quote!(&'a [u8; 32])),
            _ => {}
        }
        if let Some([element, count]) = ty.get("array").and_then(Value::as_array).map(Vec::as_slice)
        {
            // Inside a vector an array has no reader call of its own, so
            // its count is part of the element type.
            let count = usize::try_from(count.as_u64()?).ok()?;
            let element = self.element_of(element, depth + 1, views)?;
            return Some(quote!(::hopper::__runtime::BorshArray<'a, #element, #count>));
        }
        if let Some(inner) = ty.get("vec") {
            if self
                .fixed_of(inner, Context::Borsh, depth + 1)
                .is_some_and(|fixed| fixed.overlay == Overlay::U8)
            {
                return Some(quote!(&'a [u8]));
            }
            views.behind += 1;
            let element = self.element_of(inner, depth + 1, views);
            views.behind -= 1;
            let element = element?;
            return Some(quote!(::hopper::__runtime::BorshSeq<'a, #element>));
        }
        if let Some(inner) = ty.get("option") {
            let inner = self.element_of(inner, depth + 1, views)?;
            return Some(quote!(::core::option::Option<#inner>));
        }
        let (name, false) = defined(ty)? else {
            return None;
        };
        let body = &self.def(name)?["type"];
        if body.get("kind").and_then(Value::as_str) == Some("type") {
            return self.element_of(body.get("alias")?, depth + 1, views);
        }
        views.behind += 1;
        let view = self.view_of(name, depth, views);
        views.behind -= 1;
        view.map(|(ty, _)| ty)
    }

    /// The view of the struct or enum `name`, and whether it borrows.
    fn view_of(&self, name: &str, depth: usize, views: &mut Views) -> Option<(TokenStream, bool)> {
        let item = ident(name)?;
        let path = |borrows: bool| {
            if borrows {
                quote!(super::views::#item<'a>)
            } else {
                quote!(super::views::#item)
            }
        };
        if views.refused.contains(name) {
            return None;
        }
        if let Some((_, borrows, _)) = views.done.iter().find(|(done, _, _)| done == name) {
            return Some((path(*borrows), *borrows));
        }
        if let Some((_, entered)) = views.building.iter().find(|(open, _)| open == name) {
            // A type that holds itself behind a vector is the vector's
            // element type. With no vector between it would never end.
            return (*entered < views.behind).then(|| (path(true), true));
        }
        let def = self.def(name)?;
        let generic = def
            .get("generics")
            .and_then(Value::as_array)
            .is_some_and(|generics| !generics.is_empty());
        if generic || depth > MAX_DEPTH {
            return None;
        }
        let mark = views.done.len();
        views.building.push((name.to_string(), views.behind));
        let built = self.build_view(&item, def, depth, views);
        views.building.pop();
        match built {
            Some((borrows, tokens)) => {
                views.done.push((name.to_string(), borrows, tokens));
                Some((path(borrows), borrows))
            }
            None => {
                // A view finished on the way may name this one. It is
                // worked out again if something else asks for it.
                views.done.truncate(mark);
                views.refused.insert(name.to_string());
                None
            }
        }
    }

    /// The fields of a struct or of an enum variant: how each is declared,
    /// the expression that reads each, and whether any borrows.
    fn view_fields(
        &self,
        holder: &Value,
        public: bool,
        depth: usize,
        views: &mut Views,
    ) -> Option<(Shape, Vec<TokenStream>, Vec<TokenStream>, bool)> {
        let fields = fields_of(holder);
        if fields.is_empty() {
            return Some((Shape::Unit, Vec::new(), Vec::new(), false));
        }
        let named = fields.iter().all(|(name, _, _)| name.is_some());
        let unnamed = fields.iter().all(|(name, _, _)| name.is_none());
        if !named && !unnamed {
            return None;
        }
        let public = public.then(|| quote!(pub));
        let mut borrows = false;
        let mut declared = Vec::new();
        let mut built = Vec::new();
        let mut names = BTreeSet::new();
        for (name, ty, field) in fields {
            let (ty, value, borrowed) = self.input_of(ty, depth + 1, views)?;
            borrows |= borrowed;
            match name {
                Some(name) => {
                    let name = ident(&field_name(&camel_to_snake(name)))?;
                    if !names.insert(name.to_string()) {
                        return None;
                    }
                    let docs = doc_lines(field);
                    declared.push(quote!(#( #[doc = #docs] )* #public #name: #ty));
                    built.push(quote!(#name: #value));
                }
                None => {
                    declared.push(quote!(#public #ty));
                    built.push(value);
                }
            }
        }
        let shape = if named { Shape::Named } else { Shape::Tuple };
        Some((shape, declared, built, borrows))
    }

    /// The view type for the definition `def`, and whether it borrows.
    fn build_view(
        &self,
        name: &Ident,
        def: &Value,
        depth: usize,
        views: &mut Views,
    ) -> Option<(bool, TokenStream)> {
        let body = &def["type"];
        let docs = doc_lines(def);
        let spelled = def["name"].as_str()?;
        let summary = format!(
            " `{spelled}` as the IDL declares it, borrowed from the bytes it was read from."
        );
        let least = self.least_len(
            &serde_json::json!({ "defined": { "name": spelled } }),
            depth,
        );
        let (borrows, declared, read) = match body.get("kind").and_then(Value::as_str)? {
            "struct" => {
                let (shape, declared, built, borrows) =
                    self.view_fields(body, true, depth, views)?;
                let generic = borrows.then(|| quote!(<'a>));
                match shape {
                    Shape::Unit => (false, quote!(pub struct #name {}), quote!(Self {})),
                    Shape::Named => (
                        borrows,
                        quote!(pub struct #name #generic { #( #declared ),* }),
                        quote!(Self { #( #built ),* }),
                    ),
                    Shape::Tuple => (
                        borrows,
                        quote!(pub struct #name #generic ( #( #declared ),* );),
                        quote!(Self ( #( #built ),* )),
                    ),
                }
            }
            "enum" => {
                let variants = body.get("variants").and_then(Value::as_array)?;
                if variants.is_empty() || variants.len() > 256 {
                    return None;
                }
                let mut borrows = false;
                let mut declared = Vec::new();
                let mut arms = Vec::new();
                let mut names = BTreeSet::new();
                for (index, variant) in variants.iter().enumerate() {
                    let variant_name = variant
                        .get("name")
                        .and_then(Value::as_str)
                        .and_then(ident)?;
                    if !names.insert(variant_name.to_string()) {
                        return None;
                    }
                    let (shape, fields, built, borrowed) =
                        self.view_fields(variant, false, depth, views)?;
                    borrows |= borrowed;
                    let index = index as u8;
                    let (fields, built) = match shape {
                        Shape::Unit => (TokenStream::new(), TokenStream::new()),
                        Shape::Named => (quote!({ #( #fields ),* }), quote!({ #( #built ),* })),
                        Shape::Tuple => (quote!(( #( #fields ),* )), quote!(( #( #built ),* ))),
                    };
                    declared.push(quote!(#variant_name #fields));
                    arms.push(quote!(#index => Self::#variant_name #built));
                }
                let generic = borrows.then(|| quote!(<'a>));
                (
                    borrows,
                    quote!(pub enum #name #generic { #( #declared ),* }),
                    quote! {
                        match reader.u8()? {
                            #( #arms, )*
                            _ => return ::core::result::Result::Err(
                                ::hopper::__runtime::ProgramError::InvalidAccountData,
                            ),
                        }
                    },
                )
            }
            _ => return None,
        };
        let generic = borrows.then(|| quote!(<'a>));
        let gap = (!docs.is_empty()).then(|| quote!(#[doc = ""]));
        Some((
            borrows,
            quote! {
                #( #[doc = #docs] )*
                #gap
                #[doc = #summary]
                #[derive(Clone, Copy)]
                #declared

                impl<'a> ::hopper::__runtime::BorshView<'a> for #name #generic {
                    const MIN_LEN: usize = #least;

                    #[inline(always)]
                    fn read(
                        reader: &mut ::hopper::__runtime::BorshReader<'a>,
                    ) -> ::core::result::Result<Self, ::hopper::__runtime::ProgramError> {
                        ::core::result::Result::Ok(#read)
                    }
                }
            },
        ))
    }

    /// The fewest bytes a value of `ty` takes in Borsh.
    fn least_len(&self, ty: &Value, depth: usize) -> usize {
        if depth > MAX_DEPTH {
            return 0;
        }
        if let Some(fixed) = self.fixed_of(ty, Context::Borsh, depth) {
            return fixed.size;
        }
        if matches!(ty.as_str(), Some("string" | "bytes")) || ty.get("vec").is_some() {
            return 4;
        }
        if ty.get("option").is_some() {
            return 1;
        }
        if let Some([element, count]) = ty.get("array").and_then(Value::as_array).map(Vec::as_slice)
        {
            let count = count
                .as_u64()
                .and_then(|count| usize::try_from(count).ok())
                .unwrap_or(0);
            return count.saturating_mul(self.least_len(element, depth + 1));
        }
        let Some(body) = defined(ty)
            .and_then(|(name, _)| self.def(name))
            .map(|def| &def["type"])
        else {
            return 0;
        };
        let sum = |holder: &Value| {
            fields_of(holder)
                .iter()
                .map(|(_, ty, _)| self.least_len(ty, depth + 1))
                .fold(0usize, usize::saturating_add)
        };
        match body.get("kind").and_then(Value::as_str) {
            Some("struct") => sum(body),
            Some("enum") => body
                .get("variants")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .map(sum)
                .min()
                .unwrap_or(0)
                .saturating_add(1),
            Some("type") => self.least_len(&body["alias"], depth + 1),
            _ => 0,
        }
    }

    /// Account views can expose any bit pattern. An instruction decoder must
    /// reject the values Borsh rejects, including those inside borrowed slices.
    fn checked_input(&self, read: &Read) -> Option<Input> {
        if let Read::Option(inner) = read {
            let (ty, value, borrows) = self.checked_input(inner)?;
            return Some((
                quote!(::core::option::Option<#ty>),
                quote!(if reader.option()? { ::core::option::Option::Some(#value) } else { ::core::option::Option::None }),
                borrows,
            ));
        }
        let (ty, value) = self.read_tokens(read, Some(&syn::parse_quote!('a)));
        let element = quote!(element);
        let (invalid, borrows) = match read {
            Read::Encoded(_) => return None,
            Read::Fixed(fixed) => match fixed.overlay {
                Overlay::U8 | Overlay::I8 | Overlay::Int { .. } | Overlay::Bool => (None, false),
                Overlay::Enum(count) => (enum_invalid(quote!(value), count), false),
                _ => (self.invalid_overlay(fixed, quote!(value), None)?, true),
            },
            Read::List(fixed) => {
                let check = self.invalid_overlay(fixed, element, None)?;
                (
                    check.map(|check| quote!(value.iter().any(|element| #check))),
                    true,
                )
            }
            Read::Text | Read::Bytes => (None, true),
            Read::Option(_) => unreachable!(),
        };
        let value = match invalid {
            None => value,
            Some(invalid) => quote!({
                let value = #value;
                if #invalid { return ::core::result::Result::Err(::hopper::__runtime::ProgramError::InvalidAccountData); }
                value
            }),
        };
        Some((ty, value, borrows))
    }

    /// Outer None means the overlay lacks a strict decoder. Inner None means
    /// that every representable bit pattern is legal and no check is needed.
    pub(super) fn invalid_overlay(
        &self,
        fixed: &Fixed,
        value: TokenStream,
        write_layout: Option<Context>,
    ) -> Option<Option<TokenStream>> {
        Some(match &fixed.overlay {
            Overlay::Raw => return None,
            // Incoming float and wide-integer arguments keep their existing typed decoders.
            Overlay::Float(_) | Overlay::WideInt if write_layout.is_none() => return None,
            Overlay::Float(native) if write_layout == Some(Context::Borsh) => {
                let native = ident(native)?;
                Some(quote!(#native::from_le_bytes(*(#value)).is_nan()))
            }
            Overlay::Float(_) | Overlay::WideInt => None,
            Overlay::Bool => Some(quote!(::hopper::hopper_runtime::bytes_of(#value)[0] > 1)),
            Overlay::Enum(count) => enum_invalid(quote!(*(#value)), *count),
            Overlay::Array(element, _) => self
                .invalid_overlay(element, quote!(element), write_layout)?
                .map(|check| quote!((#value).iter().any(|element| #check))),
            Overlay::Struct(name) => {
                let layout =
                    self.layout(self.def(name)?, write_layout.unwrap_or(Context::Borsh), 0)?;
                let mut checks = Vec::new();
                for (index, slot) in layout.slots.iter().enumerate() {
                    let member = match &slot.name {
                        Some(name) => syn::Member::Named(ident(name)?),
                        None => syn::Member::Unnamed(index.into()),
                    };
                    checks.extend(self.invalid_overlay(
                        &slot.fixed,
                        quote!(&((#value).#member)),
                        write_layout,
                    )?);
                }
                (!checks.is_empty()).then(|| quote!((#(#checks)||*)))
            }
            Overlay::U8 | Overlay::I8 | Overlay::Key | Overlay::Int { .. } => None,
        })
    }
}

/// How the fields of a struct or of an enum variant are written.
enum Shape {
    /// No fields.
    Unit,
    /// `{ name: T }`.
    Named,
    /// `(T, U)`.
    Tuple,
}

fn enum_invalid(value: TokenStream, count: usize) -> Option<TokenStream> {
    u8::try_from(count)
        .ok()
        .map(|count| quote!((#value) >= #count))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// The generated tokens with no white space, so a pin does not depend
    /// on how a token stream spells its gaps.
    fn packed(tokens: TokenStream) -> String {
        tokens.to_string().split_whitespace().collect()
    }

    fn select(idl: &Value, names: &[&str]) -> syn::Result<TokenStream> {
        let names: Vec<_> = names.iter().map(|s| format_ident!("{}", s)).collect();
        generate(idl, &Selection::Named(names))
    }

    fn bridge() -> Value {
        json!({
            "instructions": [
                {"name": "admit", "args": [
                    {"name": "stop", "type": {"defined": {"name": "Stop"}}},
                    {"name": "class", "type": {"defined": {"name": "Class"}}},
                    {"name": "fee", "type": "u64"}
                ]},
                {"name": "route", "args": [
                    {"name": "stops", "type": {"vec": {"defined": {"name": "Stop"}}}},
                    {"name": "names", "type": {"vec": "string"}},
                    {"name": "seals", "type": {"vec": {"option": {"defined": {"name": "Seal"}}}}},
                    {"name": "legs", "type": {"array": ["string", 2]}},
                    {"name": "limits", "type": {"defined": {"name": "Limits"}}}
                ]}
            ],
            "types": [
                {"name": "Stop", "type": {"kind": "struct", "fields": [
                    {"name": "town", "type": "string"},
                    {"name": "km", "type": "u32"},
                    {"name": "toll", "type": {"option": "u64"}}
                ]}},
                {"name": "Class", "type": {"kind": "enum", "variants": [
                    {"name": "Car"},
                    {"name": "Truck", "fields": [{"name": "axles", "type": "u8"}]},
                    {"name": "Convoy", "fields": ["u16", "string"]}
                ]}},
                {"name": "Seal", "type": {"kind": "struct", "fields": [
                    {"name": "id", "type": "u64"},
                    {"name": "intact", "type": "bool"}
                ]}},
                {"name": "Limits", "type": {"kind": "struct", "fields": [
                    {"name": "cap", "type": {"option": "u64"}}
                ]}}
            ]
        })
    }

    #[test]
    fn selected_decoders_name_unsupported_fields_and_missing_instructions() {
        let idl = json!({ "instructions": [
            {"name": "ok", "args": [{"name": "flag", "type": "bool"}]},
            {"name": "problem", "args": [{"name": "data", "type": {"vec": {"defined": {"name": "Absent"}}}}]}
        ] });
        assert!(select(&idl, &["ok"]).is_ok());
        assert!(select(&idl, &["problem"])
            .unwrap_err()
            .to_string()
            .contains("problem.data"));
        assert!(select(&idl, &["unknown"])
            .unwrap_err()
            .to_string()
            .contains("no instruction `unknown`"));
        assert!(select(&idl, &["ok", "ok"])
            .unwrap_err()
            .to_string()
            .contains("selected twice"));
    }

    #[test]
    fn an_argument_of_varying_length_is_a_borrowed_view() {
        let code = packed(select(&bridge(), &["admit", "route"]).unwrap());
        for wanted in [
            // A struct that holds a string is a struct with a `&str` in it.
            "pubstructStop<'a>{pubtown:&'astr,pubkm:u32,pubtoll:::core::option::Option<u64>}",
            "constMIN_LEN:usize=9usize;",
            "Self{town:reader.str()?,km:reader.u32()?,toll:ifreader.option()?{::core::option::Option::Some(reader.u64()?)}else{::core::option::Option::None}}",
            // An enum keeps its variants, and an index it does not have
            // is refused.
            "pubenumClass<'a>{Car,Truck{axles:u8},Convoy(u16,&'astr)}",
            "matchreader.u8()?{0u8=>Self::Car,1u8=>Self::Truck{axles:reader.u8()?},2u8=>Self::Convoy(reader.u16()?,reader.str()?),_=>return::core::result::Result::Err(::hopper::__runtime::ProgramError::InvalidAccountData,),}",
            // A view that borrows nothing takes no lifetime.
            "pubstructLimits{pubcap:::core::option::Option<u64>}",
            "impl<'a>::hopper::__runtime::BorshView<'a>forLimits{",
            // A struct of fixed size inside a vector keeps its check.
            "impl<'a>::hopper::__runtime::BorshView<'a>for&'asuper::types::Seal{constMIN_LEN:usize=9usize;",
            "letvalue=reader.pod::<super::types::Seal>()?;if(::hopper::hopper_runtime::bytes_of(&((value).intact))[0]>1){return",
            "pubstructAdmit<'a>{pubstop:super::views::Stop<'a>,pubclass:super::views::Class<'a>,pubfee:u64,}",
            "Self{stop:reader.view::<super::views::Stop<'a>>()?,class:reader.view::<super::views::Class<'a>>()?,fee:reader.u64()?,}",
            "pubstops:::hopper::__runtime::BorshSeq<'a,super::views::Stop<'a>>,",
            "pubnames:::hopper::__runtime::BorshSeq<'a,&'astr>,",
            "pubseals:::hopper::__runtime::BorshSeq<'a,::core::option::Option<&'asuper::types::Seal>>,",
            "publimits:super::views::Limits,",
            // An array has no count in front.
            "legs:reader.run::<&'astr>(2usize)?,",
        ] {
            assert!(code.contains(wanted), "{wanted}");
        }
    }

    #[test]
    fn floats_wide_integers_and_nested_elements_are_read_by_value() {
        let idl = json!({
            "instructions": [{"name": "plot", "args": [
                {"name": "scale", "type": "f64"},
                {"name": "bias", "type": {"option": "f32"}},
                {"name": "points", "type": {"vec": "f32"}},
                {"name": "corners", "type": {"array": ["f64", 2]}},
                {"name": "wide", "type": "u256"},
                {"name": "grades", "type": {"vec": {"vec": {"defined": {"name": "Grade"}}}}},
                {"name": "pairs", "type": {"vec": {"array": ["string", 2]}}},
                {"name": "grid", "type": {"vec": {"option": {"array": ["u32", 3]}}}},
                {"name": "marks", "type": {"vec": {"defined": {"name": "Mark"}}}}
            ]}],
            "types": [
                {"name": "Grade", "type": {"kind": "enum", "variants": [{"name": "Low"}, {"name": "High"}]}},
                {"name": "Mark", "type": {"kind": "struct", "fields": [
                    {"name": "at", "type": "f64"},
                    {"name": "grade", "type": {"defined": {"name": "Grade"}}}
                ]}}
            ]
        });
        let code = packed(select(&idl, &["plot"]).unwrap());
        for wanted in [
            // A float is a float, and its reader refuses a NaN.
            "pubscale:f64,pubbias:::core::option::Option<f32>,",
            "scale:reader.f64()?,bias:ifreader.option()?{::core::option::Option::Some(reader.f32()?)}else{::core::option::Option::None},",
            "points:reader.seq::<f32>()?,corners:reader.run::<f64>(2usize)?,",
            // An integer wider than any Rust has is its bytes.
            "wide:reader.view::<&'a[u8;32]>()?,",
            // A plain enum inside a nested vector is an enum, and an index
            // it does not have is refused.
            "pubenumGrade{Low,High}",
            "matchreader.u8()?{0u8=>Self::Low,1u8=>Self::High,_=>return",
            "pubgrades:::hopper::__runtime::BorshSeq<'a,::hopper::__runtime::BorshSeq<'a,super::views::Grade>>,",
            // An array inside a vector carries its count in its type.
            "pubpairs:::hopper::__runtime::BorshSeq<'a,::hopper::__runtime::BorshArray<'a,&'astr,2usize>>,",
            "pubgrid:::hopper::__runtime::BorshSeq<'a,::core::option::Option<::hopper::__runtime::BorshArray<'a,u32,3usize>>>,",
            // A struct of fixed size that holds a float is read by value.
            "pubstructMark{pubat:f64,pubgrade:u8}",
            "Self{at:reader.f64()?,grade:{letvalue=reader.u8()?;if(value)>=2u8{return",
            "pubmarks:::hopper::__runtime::BorshSeq<'a,super::views::Mark>,",
        ] {
            assert!(code.contains(wanted), "{wanted}");
        }
    }

    #[test]
    fn a_type_that_holds_itself_needs_a_vector_between() {
        let idl = json!({
            "instructions": [
                {"name": "grow", "args": [{"name": "tree", "type": {"defined": {"name": "Tree"}}}]},
                {"name": "chain", "args": [{"name": "head", "type": {"defined": {"name": "Node"}}}]},
                {"name": "pile", "args": [{"name": "units", "type": {"vec": {"defined": {"name": "Unit"}}}}]}
            ],
            "types": [
                {"name": "Tree", "type": {"kind": "struct", "fields": [
                    {"name": "leaf", "type": "u8"},
                    {"name": "kids", "type": {"vec": {"defined": {"name": "Tree"}}}}
                ]}},
                {"name": "Node", "type": {"kind": "struct", "fields": [
                    {"name": "next", "type": {"option": {"defined": {"name": "Node"}}}}
                ]}},
                {"name": "Unit", "type": {"kind": "struct", "fields": []}}
            ]
        });
        let code = packed(select(&idl, &["grow"]).unwrap());
        assert!(code.contains(
            "pubstructTree<'a>{publeaf:u8,pubkids:::hopper::__runtime::BorshSeq<'a,super::views::Tree<'a>>}"
        ));
        assert!(code.contains("constMIN_LEN:usize=5usize;"));
        // An option of itself would be a struct with no end.
        assert!(select(&idl, &["chain"])
            .unwrap_err()
            .to_string()
            .contains("chain.head"));
        // A vector of values that take no bytes is a count and nothing
        // else: the sender alone would decide how long the walk runs.
        assert!(select(&idl, &["pile"])
            .unwrap_err()
            .to_string()
            .contains("pile.units"));
    }

    #[test]
    fn a_star_selects_every_instruction_and_keeps_the_bytes_of_one_it_cannot_read() {
        let idl = json!({ "instructions": [
            {"name": "setFlag", "args": [{"name": "flag", "type": "bool"}]},
            {"name": "ping", "args": []},
            {"name": "problem", "args": [
                {"name": "first", "type": "u8"},
                {"name": "data", "type": {"defined": {"name": "Pair", "generics": [{"kind": "type", "type": "u8"}]}}}
            ]}
        ] });
        let span = proc_macro2::Span::call_site();
        let code = packed(generate(&idl, &Selection::All(span)).unwrap());
        let error = generate(&idl, &Selection::AllChecked(span)).unwrap_err();
        assert!(error.to_string().contains("problem.data"));
        for wanted in [
            "pubstructSetFlag{pubflag:bool,}",
            "pubstructPing{}",
            "pubstructProblem<'a>{pubundecoded:&'a[u8]}",
            "pubfnparse(bytes:&'a[u8])->::core::result::Result<Self,::hopper::__runtime::ProgramError>{::core::result::Result::Ok(Self{undecoded:bytes})}",
        ] {
            assert!(code.contains(wanted), "{wanted}");
        }
        // Nothing here varies in length, so there is no `views` module.
        assert!(!code.contains("pubmodviews"));
        // Named, the same instruction is refused by name.
        assert!(select(&idl, &["problem"])
            .unwrap_err()
            .to_string()
            .contains("problem.data"));
    }
}
