@0 = internal constant [4 x i8] c"0_t\00"
@1 = internal constant [6 x i8] c"1_t0a\00"
@2 = internal constant [8 x i8] c"2_t0a0r\00"
@3 = internal constant [8 x i8] c"3_t0a1r\00"
@4 = internal constant [6 x i8] c"4_t1a\00"
@5 = internal constant [8 x i8] c"5_t1a0r\00"
@6 = internal constant [8 x i8] c"6_t1a1r\00"
@7 = internal constant [6 x i8] c"7_t2a\00"
@8 = internal constant [8 x i8] c"8_t2a0r\00"
@9 = internal constant [8 x i8] c"9_t2a1r\00"
@array0 = internal constant [2 x ptr] [ptr inttoptr (i64 2 to ptr), ptr inttoptr (i64 3 to ptr)]
@array1 = internal constant [2 x ptr] [ptr inttoptr (i64 0 to ptr), ptr inttoptr (i64 1 to ptr)]
@array2 = internal constant [2 x ptr] [ptr inttoptr (i64 4 to ptr), ptr inttoptr (i64 5 to ptr)]
@array3 = internal constant [2 x ptr] [ptr inttoptr (i64 6 to ptr), ptr inttoptr (i64 7 to ptr)]

define i64 @ENTRYPOINT__main() #0 {
block_0:
  %var_10 = alloca i64
  %var_49 = alloca i64
  %var_57 = alloca i64
  %var_81 = alloca i64
  %var_91 = alloca i64
  %var_98 = alloca i64
  %var_104 = alloca i64
  %var_110 = alloca i64
  call void @__quantum__rt__initialize(ptr null)
  call void @X(ptr inttoptr (i64 0 to ptr))
  call void @H(ptr inttoptr (i64 1 to ptr))
  call void @Z(ptr inttoptr (i64 1 to ptr))
  call void @Z__Adj(ptr inttoptr (i64 1 to ptr))
  call void @H__Adj(ptr inttoptr (i64 1 to ptr))
  call void @X__Adj(ptr inttoptr (i64 0 to ptr))
  store i64 0, ptr %var_10
  br label %block_1
block_1:
  %var_11 = load i64, ptr %var_10
  %var_12 = icmp slt i64 %var_11, 2
  br i1 %var_12, label %block_2, label %block_3
block_2:
  %var_145 = load i64, ptr %var_10
  %var_146_offset_chk = icmp slt i64 %var_145, 0
  %var_146_offset = select i1 %var_146_offset_chk, i64 1, i64 0
  %var_146 = getelementptr [2 x ptr], ptr @array0, i64 %var_146_offset, i64 %var_145
  %var_13 = load ptr, ptr %var_146
  call void @X(ptr %var_13)
  %var_15 = add i64 %var_145, 1
  store i64 %var_15, ptr %var_10
  br label %block_1
block_3:
  call void @__quantum__qis__ccx__body(ptr inttoptr (i64 2 to ptr), ptr inttoptr (i64 3 to ptr), ptr inttoptr (i64 4 to ptr))
  call void @CCH(ptr inttoptr (i64 2 to ptr), ptr inttoptr (i64 3 to ptr), ptr inttoptr (i64 5 to ptr))
  call void @CCZ(ptr inttoptr (i64 2 to ptr), ptr inttoptr (i64 3 to ptr), ptr inttoptr (i64 5 to ptr))
  store i64 1, ptr %var_49
  br label %block_4
block_4:
  %var_50 = load i64, ptr %var_49
  %var_51 = icmp sge i64 %var_50, 0
  br i1 %var_51, label %block_5, label %block_6
block_5:
  %var_52 = load i64, ptr %var_49
  %var_142_offset_chk = icmp slt i64 %var_52, 0
  %var_142_offset = select i1 %var_142_offset_chk, i64 1, i64 0
  %var_142 = getelementptr [2 x ptr], ptr @array0, i64 %var_142_offset, i64 %var_52
  %var_53 = load ptr, ptr %var_142
  call void @X__Adj(ptr %var_53)
  %var_143 = load i64, ptr %var_49
  %var_55 = add i64 %var_143, -1
  store i64 %var_55, ptr %var_49
  br label %block_4
block_6:
  store i64 0, ptr %var_57
  br label %block_7
block_7:
  %var_58 = load i64, ptr %var_57
  %var_59 = icmp slt i64 %var_58, 2
  br i1 %var_59, label %block_8, label %block_9
block_8:
  %var_139 = load i64, ptr %var_57
  %var_140_offset_chk = icmp slt i64 %var_139, 0
  %var_140_offset = select i1 %var_140_offset_chk, i64 1, i64 0
  %var_140 = getelementptr [2 x ptr], ptr @array0, i64 %var_140_offset, i64 %var_139
  %var_60 = load ptr, ptr %var_140
  call void @X(ptr %var_60)
  %var_62 = add i64 %var_139, 1
  store i64 %var_62, ptr %var_57
  br label %block_7
block_9:
  call void @__quantum__qis__ccx__body(ptr inttoptr (i64 2 to ptr), ptr inttoptr (i64 3 to ptr), ptr inttoptr (i64 6 to ptr))
  call void @CCH(ptr inttoptr (i64 2 to ptr), ptr inttoptr (i64 3 to ptr), ptr inttoptr (i64 7 to ptr))
  call void @CCZ(ptr inttoptr (i64 2 to ptr), ptr inttoptr (i64 3 to ptr), ptr inttoptr (i64 7 to ptr))
  call void @CCZ(ptr inttoptr (i64 2 to ptr), ptr inttoptr (i64 3 to ptr), ptr inttoptr (i64 7 to ptr))
  call void @CCH(ptr inttoptr (i64 2 to ptr), ptr inttoptr (i64 3 to ptr), ptr inttoptr (i64 7 to ptr))
  call void @__quantum__qis__ccx__body(ptr inttoptr (i64 2 to ptr), ptr inttoptr (i64 3 to ptr), ptr inttoptr (i64 6 to ptr))
  store i64 1, ptr %var_81
  br label %block_10
block_10:
  %var_82 = load i64, ptr %var_81
  %var_83 = icmp sge i64 %var_82, 0
  br i1 %var_83, label %block_11, label %block_12
block_11:
  %var_84 = load i64, ptr %var_81
  %var_136_offset_chk = icmp slt i64 %var_84, 0
  %var_136_offset = select i1 %var_136_offset_chk, i64 1, i64 0
  %var_136 = getelementptr [2 x ptr], ptr @array0, i64 %var_136_offset, i64 %var_84
  %var_85 = load ptr, ptr %var_136
  call void @X__Adj(ptr %var_85)
  %var_137 = load i64, ptr %var_81
  %var_87 = add i64 %var_137, -1
  store i64 %var_87, ptr %var_81
  br label %block_10
block_12:
  call void @__quantum__qis__m__body(ptr inttoptr (i64 0 to ptr), ptr inttoptr (i64 0 to ptr))
  call void @__quantum__qis__m__body(ptr inttoptr (i64 1 to ptr), ptr inttoptr (i64 1 to ptr))
  call void @__quantum__qis__m__body(ptr inttoptr (i64 4 to ptr), ptr inttoptr (i64 2 to ptr))
  call void @__quantum__qis__m__body(ptr inttoptr (i64 5 to ptr), ptr inttoptr (i64 3 to ptr))
  call void @__quantum__qis__m__body(ptr inttoptr (i64 6 to ptr), ptr inttoptr (i64 4 to ptr))
  call void @__quantum__qis__m__body(ptr inttoptr (i64 7 to ptr), ptr inttoptr (i64 5 to ptr))
  store i64 0, ptr %var_91
  br label %block_13
block_13:
  %var_92 = load i64, ptr %var_91
  %var_93 = icmp slt i64 %var_92, 2
  br i1 %var_93, label %block_14, label %block_15
block_14:
  %var_133 = load i64, ptr %var_91
  %var_134_offset_chk = icmp slt i64 %var_133, 0
  %var_134_offset = select i1 %var_134_offset_chk, i64 1, i64 0
  %var_134 = getelementptr [2 x ptr], ptr @array0, i64 %var_134_offset, i64 %var_133
  %var_94 = load ptr, ptr %var_134
  call void @Reset(ptr %var_94)
  %var_97 = add i64 %var_133, 1
  store i64 %var_97, ptr %var_91
  br label %block_13
block_15:
  store i64 0, ptr %var_98
  br label %block_16
block_16:
  %var_99 = load i64, ptr %var_98
  %var_100 = icmp slt i64 %var_99, 2
  br i1 %var_100, label %block_17, label %block_18
block_17:
  %var_130 = load i64, ptr %var_98
  %var_131_offset_chk = icmp slt i64 %var_130, 0
  %var_131_offset = select i1 %var_131_offset_chk, i64 1, i64 0
  %var_131 = getelementptr [2 x ptr], ptr @array1, i64 %var_131_offset, i64 %var_130
  %var_101 = load ptr, ptr %var_131
  call void @Reset(ptr %var_101)
  %var_103 = add i64 %var_130, 1
  store i64 %var_103, ptr %var_98
  br label %block_16
block_18:
  store i64 0, ptr %var_104
  br label %block_19
block_19:
  %var_105 = load i64, ptr %var_104
  %var_106 = icmp slt i64 %var_105, 2
  br i1 %var_106, label %block_20, label %block_21
block_20:
  %var_127 = load i64, ptr %var_104
  %var_128_offset_chk = icmp slt i64 %var_127, 0
  %var_128_offset = select i1 %var_128_offset_chk, i64 1, i64 0
  %var_128 = getelementptr [2 x ptr], ptr @array2, i64 %var_128_offset, i64 %var_127
  %var_107 = load ptr, ptr %var_128
  call void @Reset(ptr %var_107)
  %var_109 = add i64 %var_127, 1
  store i64 %var_109, ptr %var_104
  br label %block_19
block_21:
  store i64 0, ptr %var_110
  br label %block_22
block_22:
  %var_111 = load i64, ptr %var_110
  %var_112 = icmp slt i64 %var_111, 2
  br i1 %var_112, label %block_23, label %block_24
block_23:
  %var_124 = load i64, ptr %var_110
  %var_125_offset_chk = icmp slt i64 %var_124, 0
  %var_125_offset = select i1 %var_125_offset_chk, i64 1, i64 0
  %var_125 = getelementptr [2 x ptr], ptr @array3, i64 %var_125_offset, i64 %var_124
  %var_113 = load ptr, ptr %var_125
  call void @Reset(ptr %var_113)
  %var_115 = add i64 %var_124, 1
  store i64 %var_115, ptr %var_110
  br label %block_22
block_24:
  call void @__quantum__rt__tuple_record_output(i64 3, ptr @0)
  call void @__quantum__rt__array_record_output(i64 2, ptr @1)
  call void @__quantum__rt__result_record_output(ptr inttoptr (i64 0 to ptr), ptr @2)
  call void @__quantum__rt__result_record_output(ptr inttoptr (i64 1 to ptr), ptr @3)
  call void @__quantum__rt__array_record_output(i64 2, ptr @4)
  call void @__quantum__rt__result_record_output(ptr inttoptr (i64 2 to ptr), ptr @5)
  call void @__quantum__rt__result_record_output(ptr inttoptr (i64 3 to ptr), ptr @6)
  call void @__quantum__rt__array_record_output(i64 2, ptr @7)
  call void @__quantum__rt__result_record_output(ptr inttoptr (i64 4 to ptr), ptr @8)
  call void @__quantum__rt__result_record_output(ptr inttoptr (i64 5 to ptr), ptr @9)
  ret i64 0
}

declare void @__quantum__rt__initialize(ptr)

define internal void @X(ptr %var_2) {
block_25:
  call void @__quantum__qis__x__body(ptr %var_2)
  ret void
}

declare void @__quantum__qis__x__body(ptr)

define internal void @H(ptr %var_3) {
block_26:
  call void @__quantum__qis__h__body(ptr %var_3)
  ret void
}

declare void @__quantum__qis__h__body(ptr)

define internal void @Z(ptr %var_4) {
block_27:
  call void @__quantum__qis__z__body(ptr %var_4)
  ret void
}

declare void @__quantum__qis__z__body(ptr)

define internal void @Z__Adj(ptr %var_5) {
block_28:
  call void @__quantum__qis__z__body(ptr %var_5)
  ret void
}

define internal void @H__Adj(ptr %var_6) {
block_29:
  call void @__quantum__qis__h__body(ptr %var_6)
  ret void
}

define internal void @X__Adj(ptr %var_7) {
block_30:
  call void @__quantum__qis__x__body(ptr %var_7)
  ret void
}

declare void @__quantum__qis__ccx__body(ptr, ptr, ptr)

define internal void @CCH(ptr %var_22, ptr %var_23, ptr %var_24) {
block_31:
  call void @S(ptr %var_24)
  call void @H(ptr %var_24)
  call void @T(ptr %var_24)
  call void @CCNOT(ptr %var_22, ptr %var_23, ptr %var_24)
  call void @T__Adj(ptr %var_24)
  call void @H__Adj(ptr %var_24)
  call void @S__Adj(ptr %var_24)
  ret void
}

define internal void @S(ptr %var_25) {
block_32:
  call void @__quantum__qis__s__body(ptr %var_25)
  ret void
}

declare void @__quantum__qis__s__body(ptr)

define internal void @T(ptr %var_26) {
block_33:
  call void @__quantum__qis__t__body(ptr %var_26)
  ret void
}

declare void @__quantum__qis__t__body(ptr)

define internal void @CCNOT(ptr %var_30, ptr %var_31, ptr %var_32) {
block_34:
  call void @__quantum__qis__ccx__body(ptr %var_30, ptr %var_31, ptr %var_32)
  ret void
}

define internal void @T__Adj(ptr %var_36) {
block_35:
  call void @__quantum__qis__t__adj(ptr %var_36)
  ret void
}

declare void @__quantum__qis__t__adj(ptr)

define internal void @S__Adj(ptr %var_37) {
block_36:
  call void @__quantum__qis__s__adj(ptr %var_37)
  ret void
}

declare void @__quantum__qis__s__adj(ptr)

define internal void @CCZ(ptr %var_41, ptr %var_42, ptr %var_43) {
block_37:
  call void @H(ptr %var_43)
  call void @CCNOT(ptr %var_41, ptr %var_42, ptr %var_43)
  call void @H__Adj(ptr %var_43)
  ret void
}

declare void @__quantum__qis__m__body(ptr, ptr) #1

define internal void @Reset(ptr %var_96) {
block_38:
  call void @__quantum__qis__reset__body(ptr %var_96)
  ret void
}

declare void @__quantum__qis__reset__body(ptr) #1

declare void @__quantum__rt__tuple_record_output(i64, ptr)

declare void @__quantum__rt__array_record_output(i64, ptr)

declare void @__quantum__rt__result_record_output(ptr, ptr)

attributes #0 = { "entry_point" "output_labeling_schema" "qir_profiles"="adaptive_profile" "required_num_qubits"="8" "required_num_results"="6" }
attributes #1 = { "irreversible" }
attributes #2 = { nofree nosync nounwind willreturn memory(argmem: read) }

; module flags

!llvm.module.flags = !{!0, !1, !2, !3, !4, !5, !6, !7, !8, !9}

!0 = !{i32 1, !"qir_major_version", i32 2}
!1 = !{i32 7, !"qir_minor_version", i32 1}
!2 = !{i32 1, !"dynamic_qubit_management", i1 false}
!3 = !{i32 1, !"dynamic_result_management", i1 false}
!4 = !{i32 5, !"int_computations", !{!"i64"}}
!5 = !{i32 5, !"float_computations", !{!"double"}}
!6 = !{i32 7, !"backwards_branching", i2 3}
!7 = !{i32 1, !"arrays", i1 true}
!8 = !{i32 1, !"ir_functions", i1 true}
!9 = !{i32 1, !"writable_results", i1 true}
