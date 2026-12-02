#!/usr/bin/env python3
"""xcodebuild -resultStreamPath's lines (cli/libexec/xcstream.py): Xcode 27.2's typed JSON and how a test's output is
cut into events. The whole stream against Apple's: tests/xctest-parity (probe-result-stream)."""
import json
import os
import sys
import unittest

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "cli", "libexec"))
import xcstream  # noqa: E402
from xcresult import O, S, I, Ref  # noqa: E402


class Encoding(unittest.TestCase):
    def test_line_shape(self):
        ln = xcstream.line("testStarted", "TestEventPayload",
                           testIdentifier=O("ActionTestSummaryIdentifiableObject", identifier=S("A/b()"), name=S("b()")))
        # Xcode's: keys sorted, no spaces, "/" escaped, the payload's and the identifier's supertypes
        self.assertTrue(ln.startswith('{"_type":{"_name":"StreamedEvent"},"name":{"_type":{"_name":"String"},'
                                      '"_value":"testStarted"},"structuredPayload":{"_type":{"_name":"TestEventPayload",'
                                      '"_supertype":{"_name":"AnyStreamedEventPayload"}}'))
        self.assertIn('"_type":{"_name":"ActionTestSummaryIdentifiableObject","_supertype":{"_name":'
                      '"ActionAbstractTestSummary"}}', ln)
        self.assertIn('"_value":"A\\/b()"', ln)
        self.assertNotIn(" ", ln.replace("Test Case", ""))

    def test_empty_array_and_reference(self):
        d = xcstream.js(O("ActivityLogMessage", annotations=[], title=S("x")))
        self.assertEqual(d["annotations"], {"_type": {"_name": "Array"}})   # (no "_values" when empty)
        r = xcstream.js(Ref("0~abc", "ActionTestSummary"))
        self.assertEqual(r["targetType"]["supertype"]["name"]["_value"], "ActionTestSummaryIdentifiableObject")
        self.assertEqual(json.loads(json.dumps(r))["id"]["_value"], "0~abc")

    def test_section_parts(self):
        sec = O("ActivityLogCommandInvocationSection", domainType=S("d"), title=S("t"), commandDetails=S("c"),
                emittedOutput=S(""), duration=xcstream.D(0.5), result=S("succeeded"))
        head, sup = xcstream.part(sec, xcstream.HEAD_KEYS, "Head")
        tail, tsup = xcstream.part(sec, xcstream.TAIL_KEYS, "Tail")
        self.assertEqual((head.t, sup), ("ActivityLogCommandInvocationSectionHead", ["ActivityLogSectionHead"]))
        self.assertEqual(sorted(head.f), ["commandDetails", "domainType", "title"])
        self.assertEqual(tail.f["exitCode"].v, "0")   # (a command's tail always says its exit code)


class Chunks(unittest.TestCase):
    def test_case_output(self):
        out = ("Test Case '-[T.C a]' started.\nprinted 1\nprinted 2\n"
               "/s/C.swift:7: error: -[T.C a] : XCTAssertTrue failed\nTest Case '-[T.C a]' failed (0.1 seconds).\n")
        self.assertEqual(xcstream.chunks(out), [
            ("start", "Test Case '-[T.C a]' started.\n"),
            ("text", "printed 1\nprinted 2\n"),
            ("error", "/s/C.swift:7: error: -[T.C a] : XCTAssertTrue failed\n"),
            ("text", "Test Case '-[T.C a]' failed (0.1 seconds).\n")])

    def test_passing_case_ends_together(self):
        out = "Test Case 'x' started.\nlog\nTest Case 'x' passed (0.0 seconds).\n"
        self.assertEqual([k for k, _ in xcstream.chunks(out)], ["start", "text"])


if __name__ == "__main__":
    unittest.main()
