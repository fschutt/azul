// goast: the oracle of the Go scanner of azul-codeindex. It parses every .go file below a root with
// go/parser (the same skip rules as the scanner: hidden directories, vendor, node_modules, target),
// prints one line for each declared name, and the time it took with -j goroutines.
//
//	go run . -root DIR [-j 4] [-dump out.txt]
//
// Lines: D<TAB>path<TAB>kind<TAB>name<TAB>line<TAB>parent. Kinds: func, method, struct, interface,
// alias, typedef, const, var, field, embedded, imethod, import. A file that go/parser rejects is
// one line "ERR<TAB>path".
package main

import (
	"bufio"
	"flag"
	"fmt"
	"go/ast"
	"go/parser"
	"go/token"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"sync"
	"sync/atomic"
	"time"
)

func skipDir(name string) bool {
	if strings.HasPrefix(name, ".") && name != "." {
		return true
	}
	return name == "vendor" || name == "node_modules" || name == "target"
}

func typeName(e ast.Expr) string {
	switch t := e.(type) {
	case *ast.Ident:
		return t.Name
	case *ast.StarExpr:
		return typeName(t.X)
	case *ast.SelectorExpr:
		return t.Sel.Name
	case *ast.IndexExpr:
		return typeName(t.X)
	case *ast.IndexListExpr:
		return typeName(t.X)
	case *ast.ParenExpr:
		return typeName(t.X)
	}
	return ""
}

func main() {
	root := flag.String("root", ".", "tree to parse")
	jobs := flag.Int("j", 4, "goroutines")
	dump := flag.String("dump", "", "write the declaration lines here")
	flag.Parse()
	var files []string
	t0 := time.Now()
	filepath.WalkDir(*root, func(p string, d os.DirEntry, err error) error {
		if err != nil {
			return nil
		}
		if d.IsDir() {
			if p != *root && skipDir(d.Name()) {
				return filepath.SkipDir
			}
			return nil
		}
		if strings.HasSuffix(d.Name(), ".go") {
			files = append(files, p)
		}
		return nil
	})
	walkMs := float64(time.Since(t0).Microseconds()) / 1000
	sort.Strings(files)
	out := make([][]string, len(files))
	var next, okN, failN int64
	var wg sync.WaitGroup
	t1 := time.Now()
	for w := 0; w < *jobs; w++ {
		wg.Add(1)
		go func() {
			defer wg.Done()
			for {
				i := int(atomic.AddInt64(&next, 1)) - 1
				if i >= len(files) {
					return
				}
				src, err := os.ReadFile(files[i])
				if err != nil {
					atomic.AddInt64(&failN, 1)
					continue
				}
				fset := token.NewFileSet()
				f, err := parser.ParseFile(fset, files[i], src, parser.SkipObjectResolution)
				if err != nil {
					atomic.AddInt64(&failN, 1)
					out[i] = []string{"ERR\t" + files[i]}
					continue
				}
				atomic.AddInt64(&okN, 1)
				if *dump == "" {
					continue
				}
				var lines []string
				emit := func(kind, name string, pos token.Pos, parent string) {
					if name == "_" || name == "" {
						return
					}
					lines = append(lines, fmt.Sprintf("D\t%s\t%s\t%s\t%d\t%s", files[i], kind, name, fset.PositionFor(pos, false).Line, parent))
				}
				for _, d := range f.Decls {
					switch d := d.(type) {
					case *ast.FuncDecl:
						if d.Recv != nil && len(d.Recv.List) > 0 {
							emit("method", d.Name.Name, d.Name.Pos(), typeName(d.Recv.List[0].Type))
						} else {
							emit("func", d.Name.Name, d.Name.Pos(), "")
						}
					case *ast.GenDecl:
						for _, s := range d.Specs {
							switch s := s.(type) {
							case *ast.ImportSpec:
								lines = append(lines, fmt.Sprintf("D\t%s\timport\t%s\t%d\t", files[i], strings.Trim(s.Path.Value, "\"`"), fset.PositionFor(s.Pos(), false).Line))
							case *ast.TypeSpec:
								switch t := s.Type.(type) {
								case *ast.StructType:
									if s.Assign.IsValid() {
										emit("alias", s.Name.Name, s.Name.Pos(), "")
										continue
									}
									emit("struct", s.Name.Name, s.Name.Pos(), "")
									for _, fl := range t.Fields.List {
										if len(fl.Names) == 0 {
											emit("embedded", typeName(fl.Type), fl.Type.Pos(), s.Name.Name)
										}
										for _, n := range fl.Names {
											emit("field", n.Name, n.Pos(), s.Name.Name)
										}
									}
								case *ast.InterfaceType:
									if s.Assign.IsValid() {
										emit("alias", s.Name.Name, s.Name.Pos(), "")
										continue
									}
									emit("interface", s.Name.Name, s.Name.Pos(), "")
									for _, fl := range t.Methods.List {
										if len(fl.Names) == 0 {
											if n := typeName(fl.Type); n != "" {
												emit("embedded", n, fl.Type.Pos(), s.Name.Name)
											}
										}
										for _, n := range fl.Names {
											emit("imethod", n.Name, n.Pos(), s.Name.Name)
										}
									}
								default:
									if s.Assign.IsValid() {
										emit("alias", s.Name.Name, s.Name.Pos(), "")
									} else {
										emit("typedef", s.Name.Name, s.Name.Pos(), "")
									}
								}
							case *ast.ValueSpec:
								kind := "var"
								if d.Tok == token.CONST {
									kind = "const"
								}
								for _, n := range s.Names {
									emit(kind, n.Name, n.Pos(), "")
								}
							}
						}
					}
				}
				out[i] = lines
			}
		}()
	}
	wg.Wait()
	parseMs := float64(time.Since(t1).Microseconds()) / 1000
	var total int64
	for _, f := range files {
		if st, err := os.Stat(f); err == nil {
			total += st.Size()
		}
	}
	fmt.Printf("what=goparser threads=%d files=%d ok=%d failed=%d bytes=%d walk_ms=%.1f ms=%.1f files_per_s=%.0f mb_per_s=%.1f\n",
		*jobs, len(files), okN, failN, total, walkMs, parseMs, float64(len(files))/(parseMs/1000), float64(total)/1e6/(parseMs/1000))
	if *dump != "" {
		fh, err := os.Create(*dump)
		if err != nil {
			fmt.Println("cannot write", err)
			os.Exit(1)
		}
		w := bufio.NewWriter(fh)
		for _, ls := range out {
			for _, l := range ls {
				w.WriteString(l)
				w.WriteString("\n")
			}
		}
		w.Flush()
		fh.Close()
	}
}
