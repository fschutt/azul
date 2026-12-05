"""The Option, Vec, slice and Result types of the Python binding are plain Python values.

Run against a build of the extension (`azul.so`) with the standard library only:

    PYTHONPATH=<directory of azul.so> python3 -m unittest discover -s tests/python -v

The mapping is in docs/python_native_types.md.
"""
import os
import tempfile
import unittest

import azul
from azul import (
    AzulError,
    Dom,
    FilePath,
    IconVariants,
    Json,
    LayoutPoint,
    LayoutRect,
    LayoutSize,
    NamedGridLine,
    RawImage,
    Url,
    UrlParseErrorException,
)


def rect(x, y, w, h):
    return LayoutRect.create(LayoutPoint.create(x, y), LayoutSize.create(w, h))


class NoWrapperClasses(unittest.TestCase):
    """The wrapper classes are gone, not hidden."""

    def test_no_option_vec_slice_or_result_class_is_exported(self):
        names = [n for n in dir(azul) if not n.startswith("_")]
        wrappers = [
            n
            for n in names
            if isinstance(getattr(azul, n), type)
            and (
                n.startswith("Option")
                or n.startswith("Result")
                or n.endswith("Vec")
                or n.endswith("VecSlice")
            )
            # the error exceptions end in Exception, the base is AzulError
        ]
        self.assertEqual(wrappers, [])

    def test_the_error_base_is_an_exception(self):
        self.assertTrue(issubclass(AzulError, Exception))
        self.assertTrue(issubclass(UrlParseErrorException, AzulError))


class Options(unittest.TestCase):
    def test_an_option_argument_takes_none_or_the_value(self):
        self.assertIsNone(NamedGridLine.create("a", None).span())
        self.assertEqual(NamedGridLine.create("a", 3).span(), 3)

    def test_an_option_return_is_none_or_the_value(self):
        self.assertEqual(FilePath.create("dir/name.txt").file_name(), "name.txt")
        self.assertEqual(FilePath.create("dir/name.txt").extension(), "txt")
        self.assertIsNone(FilePath.create("dir/name").extension())
        self.assertIsNone(FilePath.empty().file_name())
        parent = FilePath.create("dir/name.txt").parent()
        self.assertIsInstance(parent, FilePath)

    def test_an_option_field_round_trips(self):
        icons = IconVariants.default()
        self.assertIsNone(icons.light)
        icons.light = "light.png"
        self.assertEqual(icons.light, "light.png")
        icons.light = None
        self.assertIsNone(icons.light)

    def test_a_wrong_type_is_a_type_error(self):
        with self.assertRaises(TypeError):
            NamedGridLine.create("a", "three")

    def test_an_integer_that_does_not_fit_is_an_overflow_error(self):
        with self.assertRaises(OverflowError):
            NamedGridLine.create("a", 2**40)


class Vecs(unittest.TestCase):
    def test_a_vec_of_classes_goes_in_and_comes_out_as_a_list(self):
        dom = Dom.create_div().with_children([Dom.create_div(), Dom.create_p_with_text("t")])
        children = dom.children
        self.assertIsInstance(children, list)
        self.assertEqual(len(children), 2)
        for child in children:
            self.assertIsInstance(child, Dom)

    def test_any_iterable_goes_in(self):
        make = Dom.create_div
        self.assertEqual(len(Dom.create_div().with_children((make(), make())).children), 2)
        self.assertEqual(len(Dom.create_div().with_children(make() for _ in range(3)).children), 3)

    def test_an_empty_vec_is_an_empty_list(self):
        dom = Dom.create_div().with_children([])
        self.assertEqual(dom.children, [])

    def test_a_list_from_a_getter_is_a_copy(self):
        dom = Dom.create_div().with_children([Dom.create_div()])
        children = dom.children
        children.append(Dom.create_div())
        self.assertEqual(len(dom.children), 1, "changing the list must not change the object")
        dom.children = children
        self.assertEqual(len(dom.children), 2, "assigning the list back changes the object")

    def test_a_large_vec(self):
        count = 20000
        dom = Dom.create_div().with_children([Dom.create_div() for _ in range(count)])
        self.assertEqual(len(dom.children), count)

    def test_a_wrong_element_is_a_type_error_that_names_its_index(self):
        with self.assertRaises(TypeError) as caught:
            Dom.create_div().with_children([Dom.create_div(), 1])
        self.assertIn("item 1", str(caught.exception))

    def test_a_str_or_a_non_iterable_is_a_type_error(self):
        for bad in ("abc", 5, None):
            with self.subTest(bad=bad):
                with self.assertRaises(TypeError):
                    Dom.create_div().with_children(bad)

    def test_a_vec_of_strings(self):
        keys = Json.parse('{"a": 1, "b": 2}').keys()
        self.assertEqual(sorted(keys), ["a", "b"])

    def test_a_vec_of_classes_in_a_class(self):
        items = Json.array([Json.int(1), Json.string("x")])
        self.assertEqual(items.len(), 2)
        values = items.to_array()
        self.assertIsInstance(values, list)
        self.assertEqual(len(values), 2)

    def test_an_option_of_a_vec_is_none_or_a_list(self):
        self.assertIsNone(Json.int(1).to_array())

    def test_a_string_with_a_lone_surrogate_raises(self):
        with self.assertRaises(UnicodeEncodeError):
            FilePath.create("\ud800")


class Bytes(unittest.TestCase):
    PIXELS = bytes(16)

    def image(self, pixels):
        return RawImage.create_rgba8(2, 2, pixels, False)

    def test_bytes_like_objects_and_ints_go_in(self):
        for pixels in (
            self.PIXELS,
            bytearray(self.PIXELS),
            memoryview(self.PIXELS),
            list(self.PIXELS),
            tuple(self.PIXELS),
            (b for b in self.PIXELS),
        ):
            with self.subTest(kind=type(pixels).__name__):
                self.assertTrue(self.image(pixels).encode_png().startswith(b"\x89PNG"))

    def test_bytes_come_out_as_bytes(self):
        out = self.image(self.PIXELS).encode_png()
        self.assertIsInstance(out, bytes)

    def test_a_byte_out_of_range_is_an_overflow_error_that_names_its_index(self):
        with self.assertRaises(OverflowError) as caught:
            self.image([0] * 15 + [256])
        self.assertIn("item 15", str(caught.exception))

    def test_a_non_int_byte_is_a_type_error(self):
        with self.assertRaises(TypeError):
            self.image([0] * 15 + ["x"])
        with self.assertRaises(TypeError):
            self.image("sixteen bytes!!!")

    def test_a_number_argument_that_does_not_fit_is_an_overflow_error(self):
        with self.assertRaises(OverflowError):
            self.image(self.PIXELS).encode_jpeg(300)


class Slices(unittest.TestCase):
    def test_a_slice_argument_takes_any_iterable_and_the_option_comes_back(self):
        union = LayoutRect.union([rect(0, 0, 10, 10), rect(20, 20, 10, 10)])
        self.assertIsInstance(union, LayoutRect)
        self.assertEqual(LayoutRect.union((rect(0, 0, 5, 5),)).size.width, 5)
        self.assertIsNotNone(LayoutRect.union(r for r in [rect(1, 1, 1, 1)]))

    def test_an_empty_slice_is_an_option_that_is_none(self):
        self.assertIsNone(LayoutRect.union([]))

    def test_a_wrong_element_is_a_type_error(self):
        with self.assertRaises(TypeError):
            LayoutRect.union([1])


class Results(unittest.TestCase):
    def test_an_ok_result_returns_the_value(self):
        url = Url.parse("https://azul.rs/guide")
        self.assertIsInstance(url, Url)
        self.assertEqual(url.to_string(), "https://azul.rs/guide")

    def test_an_err_result_raises_the_exception_of_its_error_type(self):
        with self.assertRaises(UrlParseErrorException) as caught:
            Url.parse("no scheme")
        error = caught.exception
        self.assertIsInstance(error, AzulError)
        self.assertIsInstance(error.error, azul.UrlParseError)
        self.assertTrue(str(error))

    def test_another_result_raises_its_own_exception(self):
        self.assertIsInstance(Json.parse("[1, 2]"), Json)
        with self.assertRaises(azul.JsonParseErrorException) as caught:
            Json.parse("{")
        self.assertIsInstance(caught.exception.error, azul.JsonParseError)

    def test_a_result_with_a_value_ok_and_a_file_error(self):
        with tempfile.TemporaryDirectory() as tmp:
            good = FilePath.create(os.path.join(tmp, "out.bin"))
            good.write_bytes(b"abc")
            with open(good.as_string(), "rb") as handle:
                self.assertEqual(handle.read(), b"abc")
            bad = FilePath.create(os.path.join(tmp, "missing", "out.bin"))
            with self.assertRaises(azul.FileErrorException):
                bad.write_bytes(b"abc")


if __name__ == "__main__":
    unittest.main()
