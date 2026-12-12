#!/usr/bin/env python3
"""Tests of scripts/ci/api_stub_check.py: the stub the generator writes from a small api.json, the reading of the workspace (dependencies, azul-dll's features, the
folders the stub must cover), the plan of commands, the refusal to change a checkout outside CI, and one run over the repository's own api.json
(python3 -I scripts/ci/test_api_stub_check.py)."""
import contextlib
import io
import os
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

import api_stub_check as tool  # noqa: E402


def small_api():
    """A little of api.json's shape: a widget with a constructor and a builder taking a callback, its callback typedef, an Option, a Vec and a keyword field."""
    return {
        'str': {'classes': {'String': {'struct_fields': [{'vec': {'type': 'U8Vec'}}]}}},
        'callbacks': {'classes': {
            'RefAny': {'struct_fields': [{'ptr': {'type': 'c_void'}}]},
            'CallbackInfo': {'struct_fields': [{'ptr': {'type': 'c_void'}}]},
            'Update': {'enum_fields': [{'DoNothing': {}, 'RefreshDom': {}}], 'derive': ['Debug', 'Clone', 'Copy', 'PartialEq']},
            'ButtonOnClickCallbackType': {'callback_typedef': {'fn_args': [{'type': 'RefAny'}, {'type': 'CallbackInfo'}], 'returns': {'type': 'Update'}}},
        }},
        'widgets': {'classes': {
            'Button': {
                'struct_fields': [{'label': {'type': 'String'}, 'type': {'type': 'u32'}, 'text': {'type': 'OptionString'}}],
                'derive': ['Debug', 'Clone'],
                'constructors': {'create': {'fn_args': [{'label': 'String'}], 'returns': {'type': 'Button'}}},
                'functions': {
                    'with_on_click': {
                        'fn_args': [{'self': 'value'}, {'data': 'RefAny'}, {'on_click': 'ButtonOnClickCallback'}],
                        'returns': {'type': 'Button'},
                    },
                    'is_primary': {'fn_args': [{'self': 'ref'}], 'returns': {'type': 'bool'}},
                    'dom': {'fn_args': [{'self': 'value'}], 'returns': {'type': 'Dom'}},
                },
            },
            'ButtonOnClickCallback': {'struct_fields': [{'cb': {'type': 'ButtonOnClickCallbackType'}}]},
            'Unused': {'struct_fields': [{'x': {'type': 'u8'}}]},
        }},
        'dom': {'classes': {'Dom': {'struct_fields': [{'root': {'type': 'u32'}}], 'derive': ['Debug']}}},
        'option': {'classes': {'OptionString': {'enum_fields': [{'None': {}, 'Some': {'type': 'String'}}]}}},
        'vec': {'classes': {'StringVec': {'struct_fields': [{'ptr': {'type': 'String'}, 'len': {'type': 'usize'}}]}}},
    }


def write(path, text):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding='utf-8')


def workspace(root):
    """A little workspace: dll, a kit that uses azul with a feature, an app that uses the kit and azul under another name, a crate that uses neither."""
    write(root / 'Cargo.toml', '[workspace]\nmembers = ["dll", "examples/kit", "examples/app", "examples/plain"]\n')
    write(root / 'dll' / 'Cargo.toml', '[package]\nname = "azul-dll"\nversion = "0.0.8"\n[features]\nlink-dynamic = []\n')
    write(root / 'dll' / 'src' / 'lib.rs', '// the engine\n')
    write(
        root / 'examples' / 'kit' / 'Cargo.toml',
        '[package]\nname = "kit"\nversion = "0.1.0"\n'
        '[dependencies]\nazul = { path = "../../dll", package = "azul-dll", default-features = false, optional = true }\nplain = { path = "../plain" }\n'
        '[features]\nlook = ["dep:azul"]\nui = ["look", "azul/link-dynamic", "azul?/web"]\n',
    )
    write(root / 'examples' / 'kit' / 'src' / 'lib.rs', 'use azul::widgets::Button;\npub fn b() -> Button { Button::create("x") }\n')
    write(
        root / 'examples' / 'app' / 'Cargo.toml',
        '[package]\nname = "App"\nversion = "0.1.0"\n'
        '[dependencies]\nazul = { path = "../../dll", package = "azul-dll", features = ["http"] }\nkit = { path = "../kit", features = ["ui"] }\n'
        '[target.\'cfg(target_os = "android")\'.dependencies]\nctor = "0.2"\n'
        '[dev-dependencies]\nplain = { path = "../plain" }\n',
    )
    write(root / 'examples' / 'app' / 'src' / 'lib.rs', 'use azul::dom::Dom;\nuse azul::option::OptionString;\npub fn d(_: Dom, _: OptionString) {}\n')
    write(root / 'examples' / 'plain' / 'Cargo.toml', '[package]\nname = "plain"\nversion = "0.1.0"\n')
    write(root / 'examples' / 'plain' / 'src' / 'lib.rs', 'pub struct Unused;\n')
    import json
    write(root / 'api.json', json.dumps({'0.2.0': {'api': small_api()}}))


class GeneratorTests(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.root = Path(self.dir.name)

    def tearDown(self):
        self.dir.cleanup()

    def stub(self, source):
        write(self.root / 'src.rs', source)
        text, stats = tool.generate(small_api(), [self.root / 'src.rs'])
        return text, stats

    def test_a_class_the_source_names_is_full_with_its_signatures_in_the_binding_generators_conventions(self):
        text, stats = self.stub('fn f() { let _ = Button::create("a"); }')
        self.assertIn('pub struct AzButton {', text)
        # the owned argument is `impl Into<T>`: a generic, as the Rust generator writes it
        self.assertIn('pub fn create<I0: Into<AzString>>(label: I0) -> AzButton', text)
        # the callback wrapper argument takes the raw fn-pointer typedef, the RefAny a generic
        self.assertIn('with_on_click<I0: Into<AzRefAny>>(self, data: I0, on_click: AzButtonOnClickCallbackType) -> AzButton', text)
        # self as the api says: `ref` is &self
        self.assertIn('pub fn is_primary(&self) -> bool', text)
        self.assertIn('unimplemented!()', text)
        self.assertEqual(stats['lines'], text.count('\n'))

    def test_a_keyword_field_is_escaped(self):
        text, _ = self.stub('struct X(Button);')
        self.assertIn('pub r#type: u32,', text)

    def test_what_a_full_class_returns_is_full_too_and_the_options_payload_is_there(self):
        text, _ = self.stub('struct X(Button);')
        # Dom is only RETURNED by a function of Button: the code reaches it by inference and may call its functions
        self.assertIn('pub struct AzDom {', text)
        self.assertIn('pub enum AzOptionString { None, Some(AzString) }', text)
        self.assertIn('pub fn into_option(self) -> Option<AzString>', text)

    def test_a_class_nothing_names_is_not_in_the_stub_and_one_only_a_signature_names_is_opaque(self):
        text, _ = self.stub('struct X(Button);')
        self.assertNotIn('AzUnused', text)
        # Update is named by the callback typedef only: it exists (the typedef's return type) and so does CallbackInfo
        self.assertIn('pub type AzButtonOnClickCallbackType = extern "C" fn(AzRefAny, AzCallbackInfo) -> AzUpdate;', text)
        self.assertIn('AzCallbackInfo', text)

    def test_every_class_is_reexported_under_its_modules_and_its_own_name_and_the_prelude_has_the_usual_ones(self):
        text, _ = self.stub('struct X(Button, Dom);')
        self.assertIn('pub mod widgets {', text)
        self.assertIn('pub use super::ffi::AzButton as Button;', text)
        self.assertIn('pub mod prelude {', text)
        self.assertIn('pub use super::ffi::AzDom as Dom;', text)
        # the two written by hand are there whatever the source says
        self.assertIn('pub struct AzString', text)
        self.assertIn('pub struct AzRefAny', text)

    def test_a_vec_wrapper_has_the_slices_methods_indexing_and_a_mutable_slice(self):
        text, _ = self.stub('struct X(StringVec);')
        self.assertIn('impl core::ops::Deref for AzStringVec { type Target = [AzString];', text)
        self.assertIn('impl core::ops::Index<usize> for AzStringVec', text)
        self.assertIn('pub fn as_slice_mut(&mut self) -> &mut [AzString]', text)

    def test_every_type_is_send_and_sync_as_the_real_bindings_are(self):
        text, _ = self.stub('struct X(Button);')
        self.assertIn('unsafe impl Send for AzButton {}', text)
        self.assertIn('unsafe impl Sync for AzButton {}', text)
        self.assertIn('unsafe impl Send for AzRefAny {}', text)

    def test_the_hand_written_extras_of_a_run_are_appended(self):
        write(self.root / 'src.rs', 'struct X(Button);')
        text, _ = tool.generate(small_api(), [self.root / 'src.rs'], extra_rs_more='// extra marker')
        self.assertIn('// extra marker', text)

    def test_ident_set_walks_folders_below_and_skips_target(self):
        write(self.root / 'a' / 'src' / 'lib.rs', 'fn one() {}')
        write(self.root / 'a' / 'src' / 'deep' / 'mod.rs', 'fn two() {}')
        write(self.root / 'a' / 'target' / 'junk.rs', 'fn three() {}')
        write(self.root / 'a' / 'notes.txt', 'four')
        words = tool.ident_set([self.root / 'a'])
        self.assertIn('one', words)
        self.assertIn('two', words)
        self.assertNotIn('three', words)
        self.assertNotIn('four', words)


class VariantFunctionTests(unittest.TestCase):
    """Every generated binding has a function per enum variant and a `create_default` per Default (doc/src/codegen/v2/ir_builder.rs): the code calls them."""

    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.root = Path(self.dir.name)

    def tearDown(self):
        self.dir.cleanup()

    def stub(self, source, classes):
        api = small_api()
        api['dom']['classes'].update(classes)
        write(self.root / 'src.rs', source)
        return tool.generate(api, [self.root / 'src.rs'])[0]

    def test_a_variants_function_is_named_as_the_generator_names_it(self):
        self.assertEqual(tool.variant_ctor_name('Id'), 'id')
        self.assertEqual(tool.variant_ctor_name('Draggable'), 'draggable')
        self.assertEqual(tool.variant_ctor_name('ContentEditable'), 'content_editable')
        self.assertEqual(tool.variant_ctor_name('CheckedTrue'), 'checked_true')
        self.assertEqual(tool.variant_ctor_name('None'), 'none')
        # an underscore before every capital but the first letter, as lang_rust.rs does it
        self.assertEqual(tool.variant_ctor_name('RGBA'), 'r_g_b_a')

    def test_a_variant_that_takes_the_name_of_a_trait_function_is_given_variant_after_it(self):
        self.assertEqual(tool.variant_ctor_name('Default'), 'default_variant')
        self.assertEqual(tool.variant_ctor_name('Clone'), 'clone_variant')
        self.assertEqual(tool.variant_ctor_name('Hash'), 'hash_variant')
        self.assertEqual(tool.variant_ctor_name('PartialEq'), 'partial_eq_variant')
        self.assertEqual(tool.variant_ctor_name('Cmp'), 'cmp_variant')

    def test_an_enum_has_a_function_per_variant_with_the_payload_as_the_argument(self):
        text = self.stub('struct X(Attr);', {'Attr': {'enum_fields': [{
            'Id': {'type': 'String'}, 'Draggable': {'type': 'bool'}, 'Required': {}, 'ContentEditable': {'type': 'bool'}, 'Default': {}}],
            'derive': ['Debug', 'Clone']}})
        self.assertIn('pub fn id<I0: Into<AzString>>(payload: I0) -> AzAttr {', text)
        self.assertIn('pub fn draggable(payload: bool) -> AzAttr {', text)
        self.assertIn('pub fn content_editable(payload: bool) -> AzAttr {', text)
        self.assertIn('pub fn required() -> AzAttr {', text)
        self.assertIn('pub fn default_variant() -> AzAttr {', text)

    def test_an_option_has_none_and_some_and_a_plain_enum_has_a_function_per_variant_too(self):
        write(self.root / 'src.rs', 'struct X(Button, Update);')
        text = tool.generate(small_api(), [self.root / 'src.rs'])[0]
        self.assertIn('pub fn none() -> AzOptionString {', text)
        self.assertIn('pub fn some<I0: Into<AzString>>(payload: I0) -> AzOptionString {', text)
        self.assertIn('pub fn do_nothing() -> AzUpdate {', text)
        self.assertIn('pub fn refresh_dom() -> AzUpdate {', text)

    def test_a_function_api_json_lists_under_the_same_name_is_the_only_one(self):
        text = self.stub('struct X(Mode);', {'Mode': {
            'enum_fields': [{'A': {}, 'B': {}}], 'derive': ['Debug'],
            'functions': {'a': {'fn_args': [{'self': 'ref'}], 'returns': {'type': 'bool'}}}}})
        self.assertEqual(text.count('pub fn a('), 1)
        self.assertIn('pub fn a(&self) -> bool {', text)
        self.assertIn('pub fn b() -> AzMode {', text)

    def test_a_type_with_a_default_has_create_default_and_one_without_has_none(self):
        text = self.stub('struct X(WithDefault, Without);', {
            'WithDefault': {'struct_fields': [{'x': {'type': 'u8'}}], 'derive': ['Debug']},
            'Without': {'struct_fields': [{'x': {'type': 'u8'}}], 'derive': ['Debug']}})
        self.assertNotIn('pub fn create_default', text)
        text = self.stub('struct X(WithDefault);', {
            'WithDefault': {'struct_fields': [{'x': {'type': 'u8'}}], 'derive': ['Debug'], 'custom_impls': ['Default']}})
        self.assertIn('pub fn create_default() -> AzWithDefault {', text)


class AliasTests(unittest.TestCase):
    """The aliases of api.json (`PhysicalPositionI32 = PhysicalPosition<i32>`) become types of their own."""

    def api(self):
        return {
            'geom': {'classes': {
                'PhysicalPosition': {
                    'struct_fields': [{'x': {'type': 'T'}, 'y': {'type': 'T'}}],
                    'derive': ['Copy', 'Clone', 'PartialEq'], 'generic_params': ['T'],
                },
                'PhysicalPositionI32': {'type_alias': {'target': 'PhysicalPosition', 'generic_args': ['i32']}},
                'PhysicalPositionVec': {'type_alias': {'target': 'PhysicalPosition', 'generic_args': ['Heavy']}, 'derive': ['Copy']},
                'Heavy': {'struct_fields': [{'name': {'type': 'String'}}], 'derive': ['Clone']},
                'ScanCode': {'type_alias': {'target': 'u32'}},
                'Handle': {'type_alias': {'target': 'c_void', 'ref_kind': 'constptr'}},
                'Window': {'struct_fields': [{'at': {'type': 'PhysicalPositionI32'}, 'code': {'type': 'ScanCode'}, 'raw': {'type': 'Handle'}}]},
            }},
            'str': {'classes': {'String': {'struct_fields': [{'vec': {'type': 'U8Vec'}}]}}},
        }

    def stub(self):
        with tempfile.TemporaryDirectory() as d:
            (Path(d) / 'src.rs').write_text('struct X(Window, PhysicalPositionVec);', encoding='utf-8')
            return tool.generate(self.api(), [Path(d) / 'src.rs'])[0]

    def test_a_generic_alias_has_the_fields_of_what_it_names_with_the_arguments_in_place(self):
        text = self.stub()
        self.assertIn('pub struct AzPhysicalPositionI32 {\n    pub x: i32,\n    pub y: i32,\n}', text)
        self.assertIn('impl Copy for AzPhysicalPositionI32 {}', text)

    def test_an_alias_of_a_primitive_or_a_pointer_is_a_type(self):
        text = self.stub()
        self.assertIn('pub type AzScanCode = u32;', text)
        self.assertIn('pub type AzHandle = *const core::ffi::c_void;', text)

    def test_an_alias_is_copy_only_when_its_arguments_are_even_if_it_lists_copy(self):
        text = self.stub()
        self.assertIn('pub struct AzPhysicalPositionVec {\n    pub x: AzHeavy,', text)
        self.assertNotIn('impl Copy for AzPhysicalPositionVec', text)

    def test_the_classes_a_full_class_has_in_its_fields_are_full(self):
        text = self.stub()
        # Heavy is only named by an alias argument and a field: it has its fields (the code reads `heavy.name`)
        self.assertIn('pub struct AzHeavy {\n    pub name: AzString,', text)


class WorkspaceTests(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.root = Path(self.dir.name).resolve()
        workspace(self.root)
        self.manifests = tool.all_manifests(self.root)

    def tearDown(self):
        self.dir.cleanup()

    def test_packages_are_found_by_name(self):
        by_name = tool.packages_by_name(self.manifests)
        self.assertEqual(sorted(by_name), ['App', 'azul-dll', 'kit', 'plain'])
        self.assertEqual(by_name['kit'], self.root / 'examples' / 'kit')

    def test_the_azul_dependency_is_found_under_any_name_and_in_any_table(self):
        by_path = {p.parent.name: m for p, m in self.manifests.items()}
        self.assertEqual(tool.azul_keys(by_path['kit']), ['azul'])
        self.assertEqual(tool.azul_keys(by_path['app']), ['azul'])
        self.assertEqual(tool.azul_keys(by_path['plain']), [])
        specs = tool.dep_specs(by_path['app'])
        self.assertIn('ctor', specs, 'a target-specific dependency is a dependency')
        self.assertIn('plain', specs, 'a dev-dependency is a dependency')

    def test_every_feature_any_manifest_asks_of_azul_dll_is_named(self):
        # `features = ["http"]` of the app, `azul/link-dynamic` and the weak `azul?/web` of the kit's [features]
        self.assertEqual(tool.azul_features(self.manifests), {'http', 'link-dynamic', 'web'})

    def test_the_closure_follows_path_dependencies_and_leaves_the_dll_out(self):
        by_name = tool.packages_by_name(self.manifests)
        used = tool.closure(by_name, ['App'])
        self.assertEqual(sorted(d.name for d in used), ['app', 'kit', 'plain'])
        self.assertNotIn(self.root / 'dll', used)
        with self.assertRaises(SystemExit):
            tool.closure(by_name, ['Nobody'])

    def test_the_stub_manifest_is_azul_dll_with_lib_azul_every_feature_and_no_build_script(self):
        text = tool.stub_manifest('0.0.8', {'http', 'link-dynamic'})
        data = tool.tomllib.loads(text)
        self.assertEqual(data['package']['name'], 'azul-dll')
        self.assertEqual(data['package']['version'], '0.0.8')
        self.assertIs(data['package']['build'], False)
        self.assertEqual(data['lib']['name'], 'azul')
        self.assertEqual(sorted(data['features']), ['http', 'link-dynamic'])
        self.assertNotIn('dependencies', data)

    def test_the_stub_covers_what_the_crates_that_use_azul_name_and_nothing_a_crate_without_it_names(self):
        text, stats, manifest, scanned = tool.stub_for(self.root, ['App'])
        self.assertEqual(sorted(p.name for p in scanned), ['app', 'kit'], 'plain does not use azul: it is not read')
        self.assertIn('pub struct AzButton {', text, 'named by the kit')
        self.assertIn('pub struct AzDom {', text, 'named by the app')
        self.assertIn('"link-dynamic" = []', manifest)
        self.assertIn('version = "0.0.8"', manifest)

    def test_the_stub_takes_the_place_of_the_dll(self):
        tool.swap_in_stub(self.root, '// stub\n', tool.stub_manifest('0.0.8', {'a'}))
        self.assertEqual((self.root / 'dll' / 'src' / 'lib.rs').read_text(), '// stub\n')
        self.assertIn('build = false', (self.root / 'dll' / 'Cargo.toml').read_text())


class PlanTests(unittest.TestCase):
    def test_appkit_means_its_azul_feature_and_a_feature_can_be_named(self):
        self.assertEqual(tool.parse_packages(['azlin-appkit', 'AzNotes', 'x:a,b']), [('azlin-appkit', 'azul'), ('AzNotes', ''), ('x', 'a,b')])
        self.assertEqual(tool.parse_packages(['azul-appkit:look']), [('azul-appkit', 'look')])

    def test_the_commands_are_the_gates_own(self):
        plan = tool.commands([('azul-appkit', 'azul'), ('AzNotes', '')])
        labels = [label for label, _ in plan]
        self.assertEqual(labels, ['azul-appkit check', 'azul-appkit clippy', 'AzNotes check', 'AzNotes clippy'])
        self.assertEqual(plan[0][1], ['cargo', 'check', '-p', 'azul-appkit', '--features', 'azul', '--lib', '--tests'])
        self.assertEqual(plan[1][1], ['cargo', 'clippy', '-p', 'azul-appkit', '--features', 'azul', '--all-targets', '--no-deps', '--', '-D', 'warnings',
                                      '-A', 'improper_ctypes_definitions', '-A', 'improper_ctypes'])
        self.assertEqual(plan[2][1], ['cargo', 'check', '-p', 'AzNotes', '--lib', '--tests'])

    def test_a_package_that_is_not_to_be_linted_is_checked_only(self):
        plan = tool.commands([('azul-appkit', 'azul'), ('AzNotes', '')], no_clippy=['azul-appkit'])
        self.assertEqual([label for label, _ in plan], ['azul-appkit check', 'AzNotes check', 'AzNotes clippy'])

    def test_a_target_adds_a_library_check_of_that_platform_before_clippy(self):
        plan = tool.commands([('AzNotes', '')], ['x86_64-linux-android'])
        self.assertEqual([label for label, _ in plan], ['AzNotes check', 'AzNotes check x86_64-linux-android', 'AzNotes clippy'])
        self.assertEqual(plan[1][1], ['cargo', 'check', '-p', 'AzNotes', '--lib', '--target', 'x86_64-linux-android'])

    def test_every_command_runs_even_after_a_failure_and_the_summary_names_the_failed(self):
        seen = []

        def runner(argv, cwd):
            seen.append(argv[1])
            return 101 if 'clippy' in argv else 0

        plan = tool.commands([('A', ''), ('B', '')])
        with contextlib.redirect_stdout(io.StringIO()):
            results = tool.run_all(plan, '.', runner)
        self.assertEqual(seen, ['check', 'clippy', 'check', 'clippy'])
        text = tool.summary(results)
        self.assertIn('2 of 4 failed: A clippy, B clippy', text)
        self.assertIn('gap of the stub', text)
        self.assertIn('every command passed', tool.summary([('A check', 0, [])]))

    def test_a_log_is_read_as_its_distinct_errors_with_their_places(self):
        log = [
            'warning: unused variable: `x`',
            ' --> src/lib.rs:3:9',
            'error[E0599]: no method named `with_detail` found for struct `AzLocationBar` in the current scope',
            '   --> examples/azul-notes/src/ui_location.rs:101:14',
            'error[E0599]: no method named `with_detail` found for struct `AzLocationBar` in the current scope',
            '   --> examples/azul-notes/src/ui_location.rs:101:14',
            'error: this function takes 2 arguments but 3 arguments were supplied',
            '    --> examples/azul-notes/src/ui.rs:12:5',
            'error: aborting due to 3 previous errors',
            'error: could not compile `AzNotes` (lib) due to 3 previous errors',
        ]
        digest = tool.error_digest(log)
        self.assertEqual(digest, [
            'examples/azul-notes/src/ui_location.rs:101:14: no method named `with_detail` found for struct `AzLocationBar` in the current scope',
            'examples/azul-notes/src/ui.rs:12:5: this function takes 2 arguments but 3 arguments were supplied',
        ])
        self.assertEqual(tool.error_digest(log, limit=1), digest[:1])

    def test_the_summary_prints_the_digest_of_a_failed_command_only(self):
        text = tool.summary([('A check', 101, ['f.rs:1:1: boom']), ('B check', 0, [])])
        self.assertIn('STUB ERRORS of A check (1 distinct', text)
        self.assertIn('STUB   f.rs:1:1: boom', text)
        self.assertNotIn('STUB ERRORS of B check', text)

    def test_the_default_runner_shows_and_keeps_what_a_command_prints(self):
        with contextlib.redirect_stdout(io.StringIO()) as shown:
            code, lines = tool.call_and_tee([sys.executable, '-c', 'print("one"); import sys; print("error: two", file=sys.stderr); sys.exit(3)'], '.')
        self.assertEqual(code, 3)
        self.assertEqual(sorted(lines), ['error: two', 'one'])
        self.assertIn('one', shown.getvalue())


class CommandLineTests(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.root = Path(self.dir.name).resolve()
        workspace(self.root)
        self.saved = os.environ.pop('GITHUB_ACTIONS', None)

    def tearDown(self):
        if self.saved is not None:
            os.environ['GITHUB_ACTIONS'] = self.saved
        self.dir.cleanup()

    def run_main(self, *argv, runner=None):
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            code = tool.main(['--root', str(self.root)] + list(argv), runner)
        return code, out.getvalue(), err.getvalue()

    def test_a_checkout_is_not_changed_outside_ci_unless_asked(self):
        before = (self.root / 'dll' / 'Cargo.toml').read_text()
        code, _, err = self.run_main('check', 'App')
        self.assertEqual(code, 2)
        self.assertIn('refusing', err)
        self.assertEqual((self.root / 'dll' / 'Cargo.toml').read_text(), before)

    def test_a_dry_run_prints_the_plan_and_writes_nothing(self):
        before = (self.root / 'dll' / 'Cargo.toml').read_text()
        code, out, _ = self.run_main('check', 'App', '--dry-run')
        self.assertEqual(code, 0)
        self.assertIn('App check: cargo check -p App --lib --tests', out)
        self.assertEqual((self.root / 'dll' / 'Cargo.toml').read_text(), before)

    def test_no_clippy_names_the_packages_that_are_checked_and_not_linted(self):
        code, out, _ = self.run_main('check', 'Kit', 'App', '--no-clippy', 'Kit', '--dry-run')
        self.assertEqual(code, 0)
        self.assertIn('Kit check: cargo check -p Kit', out)
        self.assertNotIn('Kit clippy', out)
        self.assertIn('App clippy: cargo clippy -p App', out)

    def test_an_extra_file_is_appended_inside_the_stub(self):
        extra = self.root / 'extra.rs'
        extra.write_text('// extra marker\n', encoding='utf-8')
        out_dir = self.root / 'stub-out'
        code, _, _ = self.run_main('gen', str(out_dir), 'App', '--extra-rs', str(extra))
        self.assertEqual(code, 0)
        self.assertIn('// extra marker', (out_dir / 'src' / 'lib.rs').read_text())

    def test_gen_writes_the_stub_crate_to_a_folder_and_touches_nothing_else(self):
        out_dir = self.root / 'stub-out'
        code, out, _ = self.run_main('gen', str(out_dir), 'App')
        self.assertEqual(code, 0)
        self.assertIn('stub:', out)
        self.assertTrue((out_dir / 'Cargo.toml').is_file())
        self.assertIn('pub struct AzButton', (out_dir / 'src' / 'lib.rs').read_text())
        self.assertEqual((self.root / 'dll' / 'src' / 'lib.rs').read_text(), '// the engine\n')

    def test_in_ci_the_stub_is_swapped_in_and_every_command_runs_in_the_checkouts_root(self):
        os.environ['GITHUB_ACTIONS'] = 'true'
        ran = []
        try:
            code, out, _ = self.run_main('check', 'App', runner=lambda argv, cwd: (ran.append((argv, cwd)), 0)[1])
        finally:
            os.environ.pop('GITHUB_ACTIONS', None)
        self.assertEqual(code, 0, out)
        self.assertIn('pub struct AzButton', (self.root / 'dll' / 'src' / 'lib.rs').read_text())
        self.assertEqual([a[0][1] for a in ran], ['check', 'clippy'])
        self.assertTrue(all(c == self.root for _, c in ran))
        self.assertIn('STUB RESULT every command passed', out)

    def test_a_failed_command_makes_the_run_fail_and_its_errors_are_digested(self):
        os.environ['GITHUB_ACTIONS'] = 'true'
        log = ['error[E0061]: this function takes 1 argument but 2 arguments were supplied', '  --> examples/app/src/lib.rs:4:5']
        try:
            code, out, _ = self.run_main('check', 'App', runner=lambda argv, cwd: (101, log) if argv[1] == 'check' else 0)
        finally:
            os.environ.pop('GITHUB_ACTIONS', None)
        self.assertEqual(code, 1)
        self.assertIn('STUB   examples/app/src/lib.rs:4:5: this function takes 1 argument but 2 arguments were supplied', out)
        self.assertIn('1 of 2 failed: App check', out)


class RepositoryTests(unittest.TestCase):
    def test_the_stub_of_the_real_api_json_is_written_for_appkit_and_the_three_apps(self):
        root = HERE.parents[1]
        if not (root / 'api.json').is_file():
            self.skipTest('no api.json')
        names = [n for n in ('azlin-appkit', 'azlin-notes', 'azlin-contacts', 'azlin-tasks') if n in tool.packages_by_name(tool.all_manifests(root))]
        self.assertIn('azlin-appkit', names)
        text, stats, manifest, scanned = tool.stub_for(root, names)
        self.assertGreater(stats['classes'], 100)
        self.assertGreater(stats['full'], 50)
        self.assertIn('pub mod widgets {', text)
        self.assertIn('pub mod prelude {', text)
        if 'azlin-tasks' in names:
            self.assertIn('pub fn draggable(payload: bool) -> AzAttributeType {', text)
        self.assertEqual(text.count('{'), text.count('}'), 'braces balance')
        self.assertIn('"link-dynamic" = []', manifest)
        self.assertTrue(any(p.name == 'appkit' for p in scanned))


if __name__ == '__main__':
    unittest.main(verbosity=1)
