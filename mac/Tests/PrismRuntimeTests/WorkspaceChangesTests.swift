import Testing

@testable import PrismRuntime

@Suite struct WorkspaceChangesTests {
    /// As git writes it, with a removed line that starts with two dashes.
    private static let patch = """
        diff --git a/notes.sql b/notes.sql
        index 1c0c8f5..6b0c2a4 100644
        --- a/notes.sql
        +++ b/notes.sql
        @@ -1,3 +1,3 @@
         select 1;
        --- old note
        +++ new note

        \\ No newline at end of file
        diff --git a/logo.png b/logo.png
        new file mode 100644
        index 0000000..52c0a1b
        Binary files /dev/null and b/logo.png differ

        """

    @Test func splitsAPatchIntoFilesAndLines() {
        let lines = WorkspaceChanges(workspaceRoot: "/w", files: [], patch: Self.patch, truncated: false).lines()
        #expect(lines.map { $0.map(\.kind) } == [[.place, .same, .removed, .added, .place], [.place]])
        #expect(lines[0][2].text == "-- old note" && lines[0][3].text == "++ new note")
        #expect(lines[1][0].text == "Not a text file")
        #expect(Set(lines.joined().map(\.id)).count == 6)
    }

    @Test func splitsAFileWithWindowsLineEnds() {
        let patch = "diff --git a/a.txt b/a.txt\n@@ -1,2 +1,2 @@\n one\r\n-two\r\n+2\r\ndiff --git a/b.txt b/b.txt\n@@ -1 +1 @@\n+b\n"
        let lines = WorkspaceChanges(workspaceRoot: "/w", files: [], patch: patch, truncated: false).lines()
        #expect(lines.map { $0.map(\.text) } == [["@@ -1,2 +1,2 @@", "one", "two", "2"], ["@@ -1 +1 @@", "b"]])
    }
}
