@0 = internal constant [4 x i8] c"0_a\00"
@1 = internal constant [6 x i8] c"1_a0r\00"
@2 = internal constant [6 x i8] c"2_a1r\00"
@3 = internal constant [6 x i8] c"3_a2r\00"
@4 = internal constant [6 x i8] c"4_a3r\00"
@5 = internal constant [6 x i8] c"5_a4r\00"
@6 = internal constant [6 x i8] c"6_a5r\00"
@array0 = internal constant [6 x ptr] [ptr inttoptr (i64 0 to ptr), ptr inttoptr (i64 1 to ptr), ptr inttoptr (i64 2 to ptr), ptr inttoptr (i64 3 to ptr), ptr inttoptr (i64 4 to ptr), ptr inttoptr (i64 5 to ptr)]
@array1 = internal constant [3 x ptr] [ptr inttoptr (i64 0 to ptr), ptr inttoptr (i64 1 to ptr), ptr inttoptr (i64 2 to ptr)]
@array2 = internal constant [3 x ptr] [ptr inttoptr (i64 3 to ptr), ptr inttoptr (i64 4 to ptr), ptr inttoptr (i64 5 to ptr)]

define i64 @ENTRYPOINT__main() #0 {
block_0:
  %var_2 = alloca i64
  %var_9 = alloca i64
  %var_10 = alloca i64
  %var_14 = alloca ptr
  %var_25 = alloca i64
  %var_29 = alloca i1
  %var_40 = alloca i64
  %var_41 = alloca i64
  %var_45 = alloca ptr
  %var_55 = alloca i64
  %var_61 = alloca i64
  %var_65 = alloca i1
  %var_72 = alloca i64
  call void @__quantum__rt__initialize(ptr null)
  store i64 0, ptr %var_2
  br label %block_1
block_1:
  %var_3 = load i64, ptr %var_2
  %var_4 = icmp slt i64 %var_3, 6
  br i1 %var_4, label %block_2, label %block_3
block_2:
  %var_125 = load i64, ptr %var_2
  %var_126_offset_chk = icmp slt i64 %var_125, 0
  %var_126_offset = select i1 %var_126_offset_chk, i64 1, i64 0
  %var_126 = getelementptr [6 x ptr], ptr @array0, i64 %var_126_offset, i64 %var_125
  %var_5 = load ptr, ptr %var_126
  call void @H(ptr %var_5)
  %var_8 = add i64 %var_125, 1
  store i64 %var_8, ptr %var_2
  br label %block_1
block_3:
  store i64 33, ptr %var_9
  store i64 0, ptr %var_10
  br label %block_4
block_4:
  %var_11 = load i64, ptr %var_10
  %var_12 = icmp slt i64 %var_11, 6
  br i1 %var_12, label %block_5, label %block_6
block_5:
  %var_117 = load i64, ptr %var_10
  %var_118_offset_chk = icmp slt i64 %var_117, 0
  %var_118_offset = select i1 %var_118_offset_chk, i64 1, i64 0
  %var_118 = getelementptr [6 x ptr], ptr @array0, i64 %var_118_offset, i64 %var_117
  %var_13 = load ptr, ptr %var_118
  store ptr %var_13, ptr %var_14
  %var_15 = load i64, ptr %var_9
  %var_16 = and i64 %var_15, 1
  %var_18 = icmp ne i64 %var_16, 0
  br i1 %var_18, label %block_7, label %block_9
block_6:
  %var_22 = load i64, ptr %var_9
  %var_23 = icmp eq i64 %var_22, 0
  store i64 0, ptr %var_25
  br label %block_8
block_7:
  %var_124 = load ptr, ptr %var_14
  call void @X(ptr %var_124)
  br label %block_9
block_8:
  %var_26 = load i64, ptr %var_25
  %var_27 = icmp sle i64 %var_26, 2
  store i1 true, ptr %var_29
  br i1 %var_27, label %block_10, label %block_11
block_9:
  %var_120 = load i64, ptr %var_9
  %var_20 = ashr i64 %var_120, 1
  store i64 %var_20, ptr %var_9
  %var_122 = load i64, ptr %var_10
  %var_21 = add i64 %var_122, 1
  store i64 %var_21, ptr %var_10
  br label %block_4
block_10:
  %var_86 = load i1, ptr %var_29
  br i1 %var_86, label %block_12, label %block_13
block_11:
  store i1 false, ptr %var_29
  br label %block_10
block_12:
  %var_30 = load i64, ptr %var_25
  %var_113_offset_chk = icmp slt i64 %var_30, 0
  %var_113_offset = select i1 %var_113_offset_chk, i64 1, i64 0
  %var_113 = getelementptr [3 x ptr], ptr @array1, i64 %var_113_offset, i64 %var_30
  %var_31 = load ptr, ptr %var_113
  %var_114_offset_chk = icmp slt i64 %var_30, 0
  %var_114_offset = select i1 %var_114_offset_chk, i64 1, i64 0
  %var_114 = getelementptr [3 x ptr], ptr @array2, i64 %var_114_offset, i64 %var_30
  %var_33 = load ptr, ptr %var_114
  call void @CZ(ptr %var_31, ptr %var_33)
  %var_115 = load i64, ptr %var_25
  %var_39 = add i64 %var_115, 1
  store i64 %var_39, ptr %var_25
  br label %block_8
block_13:
  store i64 33, ptr %var_40
  store i64 0, ptr %var_41
  br label %block_14
block_14:
  %var_42 = load i64, ptr %var_41
  %var_43 = icmp slt i64 %var_42, 6
  br i1 %var_43, label %block_15, label %block_16
block_15:
  %var_105 = load i64, ptr %var_41
  %var_106_offset_chk = icmp slt i64 %var_105, 0
  %var_106_offset = select i1 %var_106_offset_chk, i64 1, i64 0
  %var_106 = getelementptr [6 x ptr], ptr @array0, i64 %var_106_offset, i64 %var_105
  %var_44 = load ptr, ptr %var_106
  store ptr %var_44, ptr %var_45
  %var_46 = load i64, ptr %var_40
  %var_47 = and i64 %var_46, 1
  %var_49 = icmp ne i64 %var_47, 0
  br i1 %var_49, label %block_17, label %block_19
block_16:
  %var_52 = load i64, ptr %var_40
  %var_53 = icmp eq i64 %var_52, 0
  store i64 0, ptr %var_55
  br label %block_18
block_17:
  %var_112 = load ptr, ptr %var_45
  call void @X(ptr %var_112)
  br label %block_19
block_18:
  %var_56 = load i64, ptr %var_55
  %var_57 = icmp slt i64 %var_56, 6
  br i1 %var_57, label %block_20, label %block_21
block_19:
  %var_108 = load i64, ptr %var_40
  %var_50 = ashr i64 %var_108, 1
  store i64 %var_50, ptr %var_40
  %var_110 = load i64, ptr %var_41
  %var_51 = add i64 %var_110, 1
  store i64 %var_51, ptr %var_41
  br label %block_14
block_20:
  %var_102 = load i64, ptr %var_55
  %var_103_offset_chk = icmp slt i64 %var_102, 0
  %var_103_offset = select i1 %var_103_offset_chk, i64 1, i64 0
  %var_103 = getelementptr [6 x ptr], ptr @array0, i64 %var_103_offset, i64 %var_102
  %var_58 = load ptr, ptr %var_103
  call void @H(ptr %var_58)
  %var_60 = add i64 %var_102, 1
  store i64 %var_60, ptr %var_55
  br label %block_18
block_21:
  store i64 0, ptr %var_61
  br label %block_22
block_22:
  %var_62 = load i64, ptr %var_61
  %var_63 = icmp sle i64 %var_62, 2
  store i1 true, ptr %var_65
  br i1 %var_63, label %block_23, label %block_24
block_23:
  %var_93 = load i1, ptr %var_65
  br i1 %var_93, label %block_25, label %block_26
block_24:
  store i1 false, ptr %var_65
  br label %block_23
block_25:
  %var_66 = load i64, ptr %var_61
  %var_98_offset_chk = icmp slt i64 %var_66, 0
  %var_98_offset = select i1 %var_98_offset_chk, i64 1, i64 0
  %var_98 = getelementptr [3 x ptr], ptr @array1, i64 %var_98_offset, i64 %var_66
  %var_67 = load ptr, ptr %var_98
  %var_99_offset_chk = icmp slt i64 %var_66, 0
  %var_99_offset = select i1 %var_99_offset_chk, i64 1, i64 0
  %var_99 = getelementptr [3 x ptr], ptr @array2, i64 %var_99_offset, i64 %var_66
  %var_69 = load ptr, ptr %var_99
  call void @CZ(ptr %var_67, ptr %var_69)
  %var_100 = load i64, ptr %var_61
  %var_71 = add i64 %var_100, 1
  store i64 %var_71, ptr %var_61
  br label %block_22
block_26:
  store i64 5, ptr %var_72
  br label %block_27
block_27:
  %var_73 = load i64, ptr %var_72
  %var_74 = icmp sge i64 %var_73, 0
  br i1 %var_74, label %block_28, label %block_29
block_28:
  %var_75 = load i64, ptr %var_72
  %var_95_offset_chk = icmp slt i64 %var_75, 0
  %var_95_offset = select i1 %var_95_offset_chk, i64 1, i64 0
  %var_95 = getelementptr [6 x ptr], ptr @array0, i64 %var_95_offset, i64 %var_75
  %var_76 = load ptr, ptr %var_95
  call void @H__Adj(ptr %var_76)
  %var_96 = load i64, ptr %var_72
  %var_79 = add i64 %var_96, -1
  store i64 %var_79, ptr %var_72
  br label %block_27
block_29:
  call void @__quantum__qis__mresetz__body(ptr inttoptr (i64 0 to ptr), ptr inttoptr (i64 0 to ptr))
  call void @__quantum__qis__mresetz__body(ptr inttoptr (i64 1 to ptr), ptr inttoptr (i64 1 to ptr))
  call void @__quantum__qis__mresetz__body(ptr inttoptr (i64 2 to ptr), ptr inttoptr (i64 2 to ptr))
  call void @__quantum__qis__mresetz__body(ptr inttoptr (i64 3 to ptr), ptr inttoptr (i64 3 to ptr))
  call void @__quantum__qis__mresetz__body(ptr inttoptr (i64 4 to ptr), ptr inttoptr (i64 4 to ptr))
  call void @__quantum__qis__mresetz__body(ptr inttoptr (i64 5 to ptr), ptr inttoptr (i64 5 to ptr))
  call void @__quantum__rt__array_record_output(i64 6, ptr @0)
  call void @__quantum__rt__result_record_output(ptr inttoptr (i64 0 to ptr), ptr @1)
  call void @__quantum__rt__result_record_output(ptr inttoptr (i64 1 to ptr), ptr @2)
  call void @__quantum__rt__result_record_output(ptr inttoptr (i64 2 to ptr), ptr @3)
  call void @__quantum__rt__result_record_output(ptr inttoptr (i64 3 to ptr), ptr @4)
  call void @__quantum__rt__result_record_output(ptr inttoptr (i64 4 to ptr), ptr @5)
  call void @__quantum__rt__result_record_output(ptr inttoptr (i64 5 to ptr), ptr @6)
  ret i64 0
}

declare void @__quantum__rt__initialize(ptr)

define internal void @H(ptr %var_7) {
block_30:
  call void @__quantum__qis__h__body(ptr %var_7)
  ret void
}

declare void @__quantum__qis__h__body(ptr)

define internal void @X(ptr %var_19) {
block_31:
  call void @__quantum__qis__x__body(ptr %var_19)
  ret void
}

declare void @__quantum__qis__x__body(ptr)

define internal void @CZ(ptr %var_35, ptr %var_36) {
block_32:
  call void @__quantum__qis__cz__body(ptr %var_35, ptr %var_36)
  ret void
}

declare void @__quantum__qis__cz__body(ptr, ptr)

define internal void @H__Adj(ptr %var_78) {
block_33:
  call void @__quantum__qis__h__body(ptr %var_78)
  ret void
}

declare void @__quantum__qis__mresetz__body(ptr, ptr) #1

declare void @__quantum__rt__array_record_output(i64, ptr)

declare void @__quantum__rt__result_record_output(ptr, ptr)

attributes #0 = { "entry_point" "output_labeling_schema" "qir_profiles"="adaptive_profile" "required_num_qubits"="6" "required_num_results"="6" }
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
